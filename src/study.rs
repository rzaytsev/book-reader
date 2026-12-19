use crate::{
    Book, CopyFormat, Kind, MAX_ZOOM, MIN_ZOOM, Place, Position, Reader, Selection,
    document::Content, notebook::Entry, selection::Location,
};
use gpui::{Context, Window, point, px};

impl Book {
    pub fn location_label(&self, index: usize) -> String {
        if index >= self.source.len() {
            return "Unavailable".into();
        }
        let label = self.source.label(index);
        let section = format!("Section {}", index + 1);
        if self.source.is_pdf() || label.as_ref() == section {
            label.to_string()
        } else {
            format!("{section} · {label}")
        }
    }

    pub fn marks(&self, displayed: &crate::Displayed) -> Vec<Selection> {
        let (Ok(notes), Ok(content)) = (&self.notebook, &displayed.content) else {
            return Vec::new();
        };
        notes
            .entries
            .iter()
            .filter(|e| matches!(e.kind, Kind::Note | Kind::Highlight))
            .filter_map(|e| {
                let selection = e.place.selection?;
                let offset = displayed.index.checked_sub(e.place.position.index)?;
                if let Content::Pdf(page) = content
                    && selection.last_block() > 0
                {
                    let text = &page.text.as_ref()?.content;
                    let part = selection.pdf_part(offset, text.len())?;
                    if !part.valid_for(content) {
                        return None;
                    }
                    let quote = part.text(content);
                    let matches = if offset == 0 {
                        e.quote.starts_with(&quote)
                    } else if offset == selection.last_block() {
                        e.quote.ends_with(&quote)
                    } else {
                        e.quote.contains(&quote)
                    };
                    return matches.then_some(part);
                }
                (offset == 0 && selection.valid_for(content) && selection.text(content) == e.quote)
                    .then_some(selection)
            })
            .collect()
    }

    // A pixel offset in a full-width chapter points at different text after a split.
    pub fn reading_anchor(&self) -> Option<Location> {
        if self.scroll.offset().y >= px(-1.) {
            return None;
        }
        let frame = self.scroll.bounds();
        let target = point(frame.center().x, frame.top() + frame.size.height * 0.25);
        self.geometry.location(
            self.displayed.index,
            self.displayed.content.as_ref().ok()?,
            target,
            true,
        )
    }

    pub fn adapt_to_width(&mut self, width: f32) {
        if self.source.is_pdf() {
            self.layout_pdf(width);
            return;
        }
        let old = self.geometry.width;
        if old <= 0. || (old - width).abs() < 1. || self.reveal.is_some() {
            return;
        }
        self.reveal = self.reading_anchor();
    }

    pub fn reveal_match(&mut self) {
        let Some(Location(index, byte)) = self.reveal.take() else {
            return;
        };
        let target = match &self.displayed.content {
            Ok(Content::Epub(_)) => {
                self.geometry
                    .text
                    .iter()
                    .find_map(|(Location(i, offset), layout)| {
                        if *i != index || byte < *offset || byte - offset > layout.len() {
                            return None;
                        }
                        layout.position_for_index(byte - offset)
                    })
            }
            Ok(Content::Pdf(page)) => self
                .geometry
                .pdf
                .get(&self.displayed.index)
                .and_then(|b| b.get())
                .and_then(|bounds| {
                    let glyph = page
                        .text
                        .as_ref()?
                        .glyphs
                        .iter()
                        .find(|g| g.range.end > byte)?;
                    Some(
                        bounds.origin
                            + point(
                                bounds.size.width * glyph.rect[0],
                                bounds.size.height * glyph.rect[1],
                            ),
                    )
                }),
            _ => None,
        };
        if let Some(target) = target {
            let frame = self.scroll.bounds();
            let offset = self.scroll.offset();
            let max = self.scroll.max_offset();
            let x = if target.x < frame.left() || target.x > frame.right() {
                (offset.x + frame.left() + px(20.) - target.x).clamp(-max.width, px(0.))
            } else {
                offset.x
            };
            let y = (offset.y + frame.top() + frame.size.height * 0.25 - target.y)
                .clamp(-max.height, px(0.));
            self.scroll.set_offset(point(x, y));
        }
    }
}

impl Reader {
    pub fn toggle_split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.is_some() || self.opening {
            return;
        }
        self.diagram = None;
        if self.split.take().is_none() {
            let Some(book) = self.book() else { return };
            if self.tabs.len() == 1 {
                self.open_inner(book.path.clone(), Some(book.position()), window, cx);
                return;
            }
            let left = if self.active_tab == 0 {
                1
            } else {
                self.active_tab - 1
            };
            self.split = Some([left, self.active_tab]);
        }
        cx.notify();
    }

    pub fn history(&mut self, back: bool, window: &Window, cx: &mut Context<Self>) {
        let Some(book) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        if book.loading || self.picker.is_some() || self.diagram.is_some() {
            return;
        }
        let current = book.position();
        let Some(position) = (if back {
            book.back.pop()
        } else {
            book.forward.pop()
        }) else {
            return;
        };
        if back {
            book.forward.push(current)
        } else {
            book.back.push(current)
        }
        self.navigate(
            Place {
                position,
                selection: None,
            },
            false,
            window,
            cx,
        );
    }

    pub fn arrive(&mut self, tab: usize, place: Place, cx: &mut Context<Self>) {
        let book = &mut self.tabs[tab];
        let Position { x, y, zoom, .. } = place.position;
        book.geometry = Default::default();
        book.pdf_width = 0.;
        book.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        book.scroll.set_offset(point(px(x.min(0.)), px(y.min(0.))));

        let selection = place.selection.filter(|s| {
            book.displayed.content.as_ref().is_ok_and(|content| {
                if let Content::Pdf(page) = content
                    && s.last_block() > 0
                {
                    return s.last_block() < book.source.len() - book.displayed.index
                        && s.last_block() <= 128
                        && page.text.as_ref().is_some_and(|text| {
                            text.content.is_char_boundary(s.anchor.min(s.end).1)
                        });
                }
                s.valid_for(content)
            })
        });
        book.reveal = selection.map(|s| s.anchor.min(s.end));
        if std::mem::take(&mut book.land_at_bottom) {
            book.scroll.scroll_to_bottom();
            self.queue_tab_save(tab, cx);
        } else {
            book.save_position(&self.storage);
        }
        if tab == self.active_tab {
            self.clear_selection();
            self.selection = selection;
        }
        cx.notify();
    }

    pub fn selection_action(
        &mut self,
        format: CopyFormat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selection_menu = None;
        if matches!(format, CopyFormat::Ask) {
            self.ask_chat(window, cx);
        } else if matches!(format, CopyFormat::Translate) {
            self.translate_selection(cx);
        } else if let CopyFormat::Save(kind) = format {
            self.annotate(kind, window, cx);
        } else {
            self.copy_selection(format, cx);
        }
        cx.notify();
    }

    pub fn annotate(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        let Some(book) = self.book() else { return };
        if self.picker.is_some() || self.opening || book.loading {
            return;
        }
        if book.displayed.content.is_err() {
            return;
        }
        let selection = self
            .selection
            .filter(|s| s.end != s.anchor && kind != Kind::Bookmark);
        let quote = selection
            .map(|s| book.selection_text(s))
            .unwrap_or_default();
        if kind != Kind::Bookmark && quote.trim().is_empty() {
            return;
        }
        let entry = Entry::new(
            kind,
            Place {
                position: book.position(),
                selection,
            },
            quote,
            String::new(),
        );
        if matches!(kind, Kind::Card | Kind::Note) {
            self.compose(entry, window, cx);
        } else if let Err(e) = self.write_entry(entry, cx) {
            self.error = Some(format!("Cannot save {}. {e:#}", kind.label()).into());
            cx.notify();
        }
    }

    pub fn write_entry(&mut self, entry: Entry, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let book = &mut self.tabs[self.active_tab];
        let label = book.location_label(entry.place.position.index);
        let notes = book
            .notebook
            .as_mut()
            .map_err(|e| anyhow::anyhow!("{e:#}"))?;
        let duplicate = notes.entries.iter().any(|e| {
            e.kind == entry.kind
                && match entry.kind {
                    Kind::Bookmark => e.place.position == entry.place.position,
                    Kind::Highlight => {
                        e.place.position.index == entry.place.position.index
                            && e.place.selection == entry.place.selection
                            && entry.quote == e.quote
                    }
                    _ => false,
                }
        });
        if !duplicate {
            notes.save(entry, &book.title, &label)?;
        }
        self.sync_notebook(cx);
        self.clear_selection();
        Ok(())
    }

    pub fn sync_notebook(&mut self, cx: &mut Context<Self>) {
        let book = &self.tabs[self.active_tab];
        let path = book.path.clone();
        let Ok(notes) = &book.notebook else { return };
        if self.tabs.iter().filter(|b| b.path == path).count() > 1 {
            let copy = notes.clone();
            for (i, b) in self.tabs.iter_mut().enumerate() {
                if i != self.active_tab && b.path == path {
                    b.notebook = Ok(copy.clone());
                }
            }
        }
        self.error = None;
        cx.notify();
    }
}
