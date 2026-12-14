use super::*;
use crate::{
    Kind, Place,
    notebook::Entry,
    search::{Hit, Index},
    settings::Position,
    view::button,
};
use std::sync::OnceLock;

pub(super) enum Mode {
    Library,
    Chat(Box<super::chat::Chat>),
    Find {
        index: Arc<OnceLock<Index>>,
        hits: Vec<Hit>,
    },
    Saved(Vec<Entry>),
    Compose(Entry),
    Review {
        cards: Vec<Entry>,
        revealed: bool,
    },
}

impl Mode {
    pub(super) fn placeholder(&self) -> &'static str {
        match self {
            Self::Chat(_) => "Ask a question…",
            Self::Library => "Fuzzy search by file name or folder",
            Self::Find { .. } => "Find text in this book",
            Self::Saved(_) => "Filter bookmarks, notes, highlights and cards",
            Self::Compose(entry) if entry.kind == Kind::Card => "Write a question for this passage",
            _ => "Write a note",
        }
    }
}

impl Reader {
    pub fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(book) = self.book() else { return };
        self.show_panel(
            Mode::Find {
                index: book.search.clone(),
                hits: Vec::new(),
            },
            window,
            cx,
        );
    }

    pub fn notebook(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(book) = self.book() else { return };
        match &book.notebook {
            Ok(notes) => self.show_panel(Mode::Saved(notes.entries.clone()), window, cx),
            Err(error) => {
                self.error = Some(format!("Cannot open notebook. {error:#}").into());
                cx.notify();
            }
        }
    }

    pub fn compose(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        self.show_panel(Mode::Compose(entry), window, cx);
    }

    fn show_panel(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.is_some() || self.opening || self.book().is_none_or(|b| b.loading) {
            return;
        }
        self.diagram = None;
        self.selection_menu = None;
        self.pointer_released(cx);
        let reader = cx.weak_entity();
        let colors = self.settings.theme.colors();
        let source = self.book().unwrap().source.clone();
        self.picker = Some(cx.new(|cx: &mut Context<Picker>| {
            let focus = cx.focus_handle();
            focus.focus(window);
            let mut picker = Picker::base(reader, colors, focus, mode);
            if let Mode::Find { index, .. } = &picker.mode
                && index.get().is_none()
            {
                let index = index.clone();
                picker.scanning = true;
                let build = cx.background_spawn(async move {
                    index.get_or_init(|| Index::build(&source));
                });
                cx.spawn(async move |picker, cx| {
                    build.await;
                    picker
                        .update(cx, |picker, cx| {
                            picker.scanning = false;
                            picker.filter_panel(cx);
                            cx.notify();
                        })
                        .ok();
                })
                .detach();
            } else {
                picker.filter_panel(cx);
            }
            picker
        }));
        cx.notify();
    }
}

impl Picker {
    pub(super) fn filter_panel(&mut self, cx: &mut Context<Self>) {
        self.active = 0;
        self.message = None;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.matches = Arc::default();
        self.task = None;
        match &mut self.mode {
            Mode::Find { index, hits } => {
                hits.clear();
                if index.get().is_none() || self.query.trim().is_empty() {
                    return;
                }
                let query = self.query.clone();
                let index = index.clone();
                let delay = cx
                    .background_executor()
                    .timer(std::time::Duration::from_millis(80));
                self.task = Some(cx.spawn(async move |picker, cx| {
                    delay.await;
                    let hits = cx
                        .background_spawn(async move { index.get().unwrap().find(&query) })
                        .await;
                    picker
                        .update(cx, |picker, cx| {
                            if let Mode::Find { hits: results, .. } = &mut picker.mode {
                                picker.matches = Arc::new((0..hits.len()).collect());
                                *results = hits;
                                picker.task = None;
                                cx.notify();
                            }
                        })
                        .ok();
                }));
            }
            Mode::Saved(entries) => {
                let query = self.query.to_lowercase();
                self.matches = Arc::new(
                    entries
                        .iter()
                        .enumerate()
                        .filter_map(|(i, e)| {
                            (query.is_empty()
                                || [e.kind.label(), &e.body, &e.quote]
                                    .iter()
                                    .any(|v| v.to_lowercase().contains(&query)))
                            .then_some(i)
                        })
                        .collect(),
                );
            }
            _ => {}
        }
    }

    pub(super) fn accept_panel(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let i = self.matches.get(row).copied();
        let place = match &mut self.mode {
            Mode::Find { hits, .. } => i.map(|i| &hits[i]).map(|hit| {
                let zoom = self
                    .reader
                    .upgrade()
                    .map(|r| r.read(cx).zoom())
                    .unwrap_or(100);
                Place {
                    position: Position {
                        index: hit.index,
                        zoom,
                        ..Position::default()
                    },
                    selection: Some(hit.selection),
                }
            }),
            Mode::Saved(entries) => i.map(|i| entries[i].place),
            Mode::Compose(entry) => {
                if self.query.trim().is_empty() {
                    return;
                }
                entry.body = self.query.trim().to_owned();
                let result = self.reader.update(cx, |reader, cx| {
                    reader.write_entry(entry.clone(), cx)?;
                    reader.close_picker(window, cx);
                    Ok::<_, anyhow::Error>(())
                });
                if let Ok(Err(e)) = result {
                    self.message = Some(format!("Could not save. {e:#}"));
                    cx.notify();
                }
                return;
            }
            Mode::Review { revealed, .. } => {
                *revealed = true;
                cx.notify();
                return;
            }
            _ => None,
        };
        if let Some(place) = place {
            self.reader
                .update(cx, |reader, cx| {
                    reader.close_picker(window, cx);
                    if reader
                        .book()
                        .is_some_and(|b| place.position.index < b.source.len())
                    {
                        reader.navigate(place, true, window, cx);
                    } else {
                        reader.error = Some("This location is no longer available.".into());
                    }
                })
                .ok();
        }
    }

    pub(super) fn start_review(&mut self, cx: &mut Context<Self>) {
        if let Mode::Saved(entries) = &self.mode {
            let cards: Vec<_> = entries.iter().filter(|e| e.due()).cloned().collect();
            if cards.is_empty() {
                return;
            }
            self.mode = Mode::Review {
                cards,
                revealed: false,
            };
            self.layout = None;
            self.query.clear();
            self.selected = 0..0;
            self.marked = None;
            self.matches = Arc::default();
            cx.notify();
        }
    }

    pub(super) fn grade(&mut self, remembered: bool, cx: &mut Context<Self>) {
        let Mode::Review {
            cards,
            revealed: true,
        } = &self.mode
        else {
            return;
        };
        let Some(card) = cards.last() else { return };
        let result = self.reader.update(cx, |reader, cx| {
            let book = &mut reader.tabs[reader.active_tab];
            book.notebook
                .as_mut()
                .map_err(|e| anyhow::anyhow!("{e:#}"))?
                .grade(card.id, remembered, &book.title)?;
            reader.sync_notebook(cx);
            Ok::<_, anyhow::Error>(())
        });
        if let Ok(Err(err)) = result {
            self.message = Some(format!("Could not save. {err:#}"));
        } else if let Mode::Review { cards, revealed } = &mut self.mode {
            self.message = None;
            cards.pop();
            *revealed = false;
        }
        cx.notify();
    }

    fn row(&self, i: usize, cx: &App) -> (String, String) {
        let (kind, index, text) = match &self.mode {
            Mode::Find { hits, .. } => ("Match", hits[i].index, hits[i].preview.clone()),
            Mode::Saved(entries) => {
                let entry = &entries[i];
                let text = if entry.kind == Kind::Bookmark {
                    format!("Reading position · {}% zoom", entry.place.position.zoom)
                } else if entry.body.is_empty() {
                    entry.quote.clone()
                } else {
                    entry.body.clone()
                };
                (entry.kind.label(), entry.place.position.index, text)
            }
            _ => return Default::default(),
        };
        let label = self
            .reader
            .upgrade()
            .and_then(|r| r.read(cx).book().map(|b| b.location_label(index)))
            .unwrap_or_default();
        (
            format!("{kind}  ·  {label}"),
            text.replace(['\n', '\t'], " "),
        )
    }

    pub(super) fn panel(&mut self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let c = self.colors;
        let count = self.matches.len();
        let (title, status) = match &self.mode {
            Mode::Find { index, .. } => (
                "Find in book",
                if self.scanning {
                    "Reading book text…".into()
                } else if self.task.is_some() {
                    "Searching…".into()
                } else if index.get().is_some_and(Index::empty) {
                    "No searchable text in this book.".into()
                } else if self.query.trim().is_empty() {
                    "Search all pages and sections".into()
                } else if count == 1000 {
                    "First 1,000 matches".into()
                } else {
                    if count == 1 {
                        "1 match".into()
                    } else {
                        format!("{count} matches")
                    }
                },
            ),
            Mode::Saved(_) => (
                "Notebook",
                if count == 0 && self.query.is_empty() {
                    "Bookmark a page or select text to save a passage.".into()
                } else {
                    if count == 1 {
                        "1 item".into()
                    } else {
                        format!("{count} items")
                    }
                },
            ),
            Mode::Compose(e) => (
                if e.kind == Kind::Card {
                    "New flashcard · answer below"
                } else {
                    "New note"
                },
                format!("{} to save", self.shortcut("confirm", cx)),
            ),
            Mode::Review { cards, .. } => {
                ("Flashcard review", format!("{} remaining", cards.len()))
            }
            Mode::Library | Mode::Chat(_) => unreachable!(),
        };
        let mut header = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(rgb(c.border))
            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(title));
        if let Mode::Saved(entries) = &self.mode {
            let due = entries.iter().filter(|e| e.due()).count();
            if due > 0 {
                header = header.child(button(
                    c,
                    "review",
                    format!("Review due cards ({due})  {}", self.shortcut("review", cx)),
                    true,
                    true,
                    cx.listener(|picker, _, _, cx| picker.start_review(cx)),
                ));
            }
        }
        header = header.child(button(
            c,
            "cancel",
            "Close",
            true,
            false,
            cx.listener(|p, _, w, cx| p.cancel(w, cx)),
        ));
        let mut panel = div()
            .id("study-panel")
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .w(px(640.))
            .max_w(relative(0.93))
            .max_h(relative(0.88))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded_xl()
            .shadow_lg()
            .border_1()
            .border_color(rgb(c.border))
            .bg(rgb(c.paper))
            .text_color(rgb(c.ink))
            .child(header);
        if !matches!(self.mode, Mode::Review { .. }) {
            panel = panel.child(self.input(cx));
        }
        let excerpt = |text: String| {
            div()
                .id("excerpt")
                .overflow_y_scroll()
                .min_h_0()
                .px_5()
                .py_4()
                .text_size(px(16.))
                .line_height(px(24.))
                .child(text)
        };
        match &self.mode {
            Mode::Compose(e) => {
                panel = panel.child(excerpt(e.quote.clone())).child(
                    button(
                        c,
                        "save",
                        "Save",
                        !self.query.trim().is_empty(),
                        true,
                        cx.listener(|p, _, w, cx| p.accept_panel(0, w, cx)),
                    )
                    .flex_none()
                    .mx_4()
                    .mb_3(),
                );
            }
            Mode::Review { cards, revealed } => {
                if let Some(card) = cards.last() {
                    let content = if *revealed {
                        format!("{}\n\n{}", card.body, card.quote)
                    } else {
                        card.body.clone()
                    };
                    panel = panel.child(excerpt(content));
                    let mut controls = div().flex().flex_none().justify_center().gap_3().pb_3();
                    if *revealed {
                        controls = controls
                            .child(button(
                                c,
                                "again",
                                format!("{}   Again · 10 min", self.shortcut("again", cx)),
                                true,
                                false,
                                cx.listener(|p, _, _, cx| p.grade(false, cx)),
                            ))
                            .child(button(
                                c,
                                "remembered",
                                format!(
                                    "{}   Remembered · {}d",
                                    self.shortcut("remembered", cx),
                                    card.next_days()
                                ),
                                true,
                                true,
                                cx.listener(|p, _, _, cx| p.grade(true, cx)),
                            ));
                    } else {
                        controls = controls.child(button(
                            c,
                            "reveal",
                            "Show answer",
                            true,
                            true,
                            cx.listener(|p, _, w, cx| p.accept_panel(0, w, cx)),
                        ));
                    }
                    panel = panel.child(controls);
                } else {
                    panel = panel.child(excerpt("All caught up for now.".into()));
                }
            }
            _ if count > 0 => {
                panel =
                    panel.child(
                        uniform_list(
                            "study-results",
                            count,
                            cx.processor(move |p, range: Range<usize>, _, cx| {
                                range
                                    .map(|i| {
                                        let (label, text) = p.row(p.matches[i], cx);
                                        div()
                                            .id(i)
                                            .w_full()
                                            .h(px(58.))
                                            .px_4()
                                            .py_2()
                                            .flex()
                                            .flex_col()
                                            .justify_center()
                                            .cursor_pointer()
                                            .when(i == p.active, |el| el.bg(rgb(c.active)))
                                            .hover(move |el| el.bg(rgb(c.hover)))
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_size(px(11.))
                                                    .text_color(rgb(c.accent))
                                                    .child(label),
                                            )
                                            .child(div().truncate().text_size(px(14.)).child(text))
                                            .on_click(cx.listener(move |p, _, w, cx| {
                                                p.accept_panel(i, w, cx)
                                            }))
                                    })
                                    .collect()
                            }),
                        )
                        .track_scroll(self.scroll.clone())
                        .h(px(58. * count.min(6) as f32))
                        .min_h_0(),
                    );
            }
            _ => {}
        }
        if let Mode::Saved(entries) = &self.mode
            && let Some(&row) = self.matches.get(self.active)
        {
            let entry = &entries[row];
            if entry.kind == Kind::Note || entry.kind == Kind::Card {
                panel = panel.child(
                    div()
                        .id(("note-preview", row))
                        .overflow_y_scroll()
                        .min_h(px(48.))
                        .max_h(px(124.))
                        .px_4()
                        .py_2()
                        .border_t_1()
                        .border_color(rgb(c.border))
                        .child(entry.body.clone())
                        .child(
                            div()
                                .mt_1()
                                .text_color(rgb(c.muted))
                                .child(entry.quote.clone()),
                        ),
                );
            }
        }
        panel.child(
            div()
                .flex_none()
                .px_4()
                .py_3()
                .rounded_b_xl()
                .bg(rgb(c.panel))
                .text_size(px(12.))
                .text_color(rgb(if self.message.is_some() {
                    c.error_text
                } else {
                    c.muted
                }))
                .child(self.message.clone().unwrap_or(status)),
        )
    }
}
