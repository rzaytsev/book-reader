use gpui::{
    AnyElement, App, Bounds, ClickEvent, ClipboardItem, Context, CursorStyle, ExternalPaths,
    FontWeight, MouseButton, ObjectFit, Render, SharedString, StyledText, Window, canvas, div,
    fill, img, point, prelude::*, px, rgb, rgba, size, uniform_list,
};

use crate::{
    Book, CloseTab, CloseWindow, CopyFormat, CopySelection, LineDown, LineUp, MAX_ZOOM, MIN_ZOOM,
    Next, OpenBook, Previous, QuickOpen, Reader, ResetZoom, ScrollDown, ScrollUp, SelectAllText,
    SelectTab, ShowPreferences, ToggleContents, ZoomIn, ZoomOut,
    document::{Block, Content, ListPlacement, Picture, TextKind},
    icons::icon,
    selection::{Geometry, Location, Selection, highlights},
    settings::Colors,
};

const FOOTER: f32 = 44.;

// GPUI's two-line clamp estimates space as twice the row width. A word
// wrapped early on line one can push the ellipsis outside the second line.
fn chapter_label(
    label: SharedString,
    width: f32,
    active: bool,
    family: SharedString,
    colors: Colors,
    cx: &App,
) -> impl IntoElement {
    let mut font = gpui::font(family);
    if active {
        font.weight = FontWeight::SEMIBOLD;
    }
    let mut wrapper = cx.text_system().line_wrapper(font, colors.ui_px(13.));
    let fragments = [gpui::LineFragment::Text { text: &label }];
    let split = wrapper.wrap_line(&fragments, px(width)).next();
    let lines = div()
        .flex_1()
        .min_w_0()
        .line_height(colors.ui_px(17.))
        .overflow_hidden()
        .whitespace_nowrap();
    if let Some(boundary) = split {
        let (first, rest) = label.split_at(boundary.ix);
        let last = wrapper.truncate_line(
            rest.trim_start().to_owned().into(),
            px(width),
            "…",
            &mut Vec::new(),
        );
        lines
            .child(div().child(first.trim_end().to_owned()))
            .child(div().child(last))
    } else {
        lines.child(label)
    }
}

impl Render for Reader {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.settings.colors();
        let sidebar = self.sidebar_width(window);
        let focus = self.focus_mode && self.book().is_some();
        let chat = if focus { None } else { self.chat_editor(cx) };
        let full = f32::from(window.viewport_size().width);
        let chat_width = (full * 0.34).clamp(328., 480.);
        let overlay = full - chat_width < if self.split.is_some() { 620. } else { 320. };
        let viewport = full
            - if chat.is_some() && !overlay {
                chat_width
            } else {
                0.
            };
        let docked = !focus
            && (chat.is_none() || viewport - sidebar > 435.)
            && (self.split.is_none() || viewport - sidebar > 625.);
        if docked {
            self.contents_overlay = false;
        }
        let visible = docked && self.settings.sidebar_visible;
        let width = viewport - if visible { sidebar + 6. } else { 0. };
        let body = if self.book().is_some() {
            let panes = self
                .split
                .filter(|_| !focus)
                .map(Vec::from)
                .unwrap_or_else(|| vec![self.active_tab]);
            let pane_width = (width - (panes.len() - 1) as f32) / panes.len() as f32;
            for (index, book) in self.tabs.iter_mut().enumerate() {
                if book.source.is_pdf() && !panes.contains(&index) {
                    book.pending.clear();
                    for old in book.cache.drain(..) {
                        old.release(window, cx);
                    }
                }
                if index != self.active_tab
                    || !book.sidebar.previews
                    || !(visible || self.contents_overlay)
                {
                    book.sidebar.clear_images(window, cx);
                }
            }
            for &tab in &panes {
                self.tabs[tab].adapt_to_width(pane_width);
                self.prepare_pdf(tab, window, cx);
            }
            self.tabs[self.active_tab].sync_contents();
            let book = &self.tabs[self.active_tab];
            let mut body = div()
                .flex()
                .flex_1()
                .min_h_0()
                .children(visible.then(|| self.sidebar(book, sidebar, colors, cx)))
                .children(visible.then(|| self.sidebar_divider(sidebar, colors, cx)));
            for (slot, tab) in panes.into_iter().enumerate() {
                let book = &self.tabs[tab];
                let mut geometry = Geometry {
                    width: pane_width,

                    ..Default::default()
                };
                if slot > 0 {
                    body = body.child(div().flex_none().w(px(1.)).bg(rgb(colors.border)));
                }
                let mut pane = div()
                    .id(("pane", tab))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden();
                if self.split.is_some() && !focus {
                    let active = tab == self.active_tab;
                    pane = pane.child(
                        div()
                            .id("pane-title")
                            .flex_none()
                            .px_3()
                            .h(px(32.))
                            .gap_2()
                            .flex()
                            .items_center()
                            .bg(rgb(if active { colors.active } else { colors.panel }))
                            .text_color(rgb(if active { colors.accent } else { colors.muted }))
                            .cursor_pointer()
                            .on_click(cx.listener(move |r, _, w, cx| r.select_tab(tab, w, cx)))
                            .child(icon(
                                if book.source.is_pdf() { "file" } else { "book" },
                                15.,
                                colors.accent,
                            ))
                            .child(
                                div()
                                    .truncate()
                                    .flex_1()
                                    .min_w_0()
                                    .child(book.title.clone()),
                            )
                            .when(tab < 9, |el| {
                                el.child(self.settings.shortcut(&format!("tab{}", tab + 1)))
                            }),
                    );
                }
                body = body.child(
                    pane.child(self.reading_view(tab, pane_width, colors, &mut geometry, cx))
                        .when(!focus, |el| {
                            el.child(self.footer(tab, colors, &geometry, cx))
                        }),
                );
                self.tabs[tab].geometry = geometry;
                if self.tabs[tab].reveal.is_some() {
                    cx.on_next_frame(window, move |r, _, cx| {
                        if let Some(book) = r.tabs.get_mut(tab)
                            && book.reveal.is_some()
                        {
                            book.reveal_match();
                            r.queue_tab_save(tab, cx);
                            cx.notify();
                        }
                    });
                }
            }
            if let Some(chat) = chat {
                body = body.relative().child(
                    div()
                        .w(px(chat_width))
                        .flex_none()
                        .h_full()
                        .when(overlay, |el| el.absolute().right_0().top_0().shadow_lg())
                        .child(chat),
                );
            }
            if self.contents_overlay {
                body = body.relative().child(
                    div()
                        .id("floating-contents")
                        .absolute()
                        .left_0()
                        .top_0()
                        .h_full()
                        .flex()
                        .occlude()
                        .shadow_lg()
                        .child(self.sidebar(&self.tabs[self.active_tab], sidebar, colors, cx)),
                );
            }
            body.into_any_element()
        } else {
            self.welcome(f32::from(window.viewport_size().height), colors, cx)
        };
        div()
            .id("book-reader")
            .key_context("BookReader")
            .track_focus(&self.focus)
            .relative()
            .on_action(cx.listener(|r, _: &crate::ToggleFocus, w, cx| r.toggle_focus(w, cx)))
            .on_action(cx.listener(|r, _: &crate::ToggleTrim, _, cx| r.toggle_trim(cx)))
            .on_action(cx.listener(|r, _: &crate::AskChat, w, cx| r.ask_chat(w, cx)))
            .on_action(cx.listener(|r, _: &crate::FindInBook, w, cx| r.find(w, cx)))
            .on_action(
                cx.listener(|r, _: &crate::Bookmark, w, cx| {
                    r.annotate(crate::Kind::Bookmark, w, cx)
                }),
            )
            .on_action(cx.listener(|r, _: &crate::ShowNotebook, w, cx| r.notebook(w, cx)))
            .on_action(cx.listener(|r, _: &crate::ToggleSplit, w, cx| r.toggle_split(w, cx)))
            .on_action(cx.listener(|r, _: &crate::GoBack, w, cx| r.history(true, w, cx)))
            .on_action(cx.listener(|r, _: &crate::GoForward, w, cx| r.history(false, w, cx)))
            .on_action(cx.listener(|reader, _: &OpenBook, window, cx| reader.pick(window, cx)))
            .on_action(cx.listener(|reader, _: &CloseWindow, window, cx| {
                reader.prepare_to_close(cx);
                window.remove_window();
            }))
            .on_action(cx.listener(|reader, _: &CloseTab, window, cx| {
                if reader.close_focused_chat(window, cx) {
                    return;
                }
                if reader.picker.is_some() {
                    reader.close_picker(window, cx);
                } else if reader.diagram.take().is_some() {
                    cx.notify();
                } else if reader.tabs.is_empty() {
                    reader.prepare_to_close(cx);
                    window.remove_window();
                } else {
                    reader.close_tab(reader.active_tab, window, cx);
                }
            }))
            .on_action(cx.listener(|reader, tab: &SelectTab, window, cx| {
                reader.select_tab(tab.0, window, cx);
            }))
            .on_action(
                cx.listener(|reader, _: &QuickOpen, window, cx| reader.toggle_picker(window, cx)),
            )
            .on_action(cx.listener(|reader, _: &ShowPreferences, window, cx| {
                if reader.picker.is_some() {
                    reader.close_picker(window, cx);
                }
                reader.show_preferences(cx);
            }))
            .on_action(cx.listener(|reader, _: &CopySelection, _, cx| {
                if reader.picker.is_none() {
                    reader.copy_selection(CopyFormat::Plain, cx);
                }
            }))
            .on_action(cx.listener(|reader, _: &SelectAllText, _, cx| {
                if reader.picker.is_none() {
                    reader.select_all_text(cx);
                }
            }))
            .on_action(
                cx.listener(|reader, _: &Previous, window, cx| reader.move_by(-1, window, cx)),
            )
            .on_action(cx.listener(|reader, _: &Next, window, cx| reader.move_by(1, window, cx)))
            .on_action(cx.listener(move |reader, _: &ToggleContents, _, cx| {
                reader.toggle_contents(docked, cx)
            }))
            .on_action(
                cx.listener(|reader, _: &ZoomIn, _, cx| reader.change_zoom(reader.zoom() + 10, cx)),
            )
            .on_action(
                cx.listener(|reader, _: &ZoomOut, _, cx| {
                    reader.change_zoom(reader.zoom() - 10, cx)
                }),
            )
            .on_action(cx.listener(|reader, _: &ResetZoom, _, cx| reader.change_zoom(100, cx)))
            .on_action(cx.listener(|reader, _: &ScrollUp, window, cx| {
                reader.scroll_reading(1., true, window, cx)
            }))
            .on_action(cx.listener(|reader, _: &ScrollDown, window, cx| {
                reader.scroll_reading(-1., true, window, cx)
            }))
            .on_action(cx.listener(|reader, _: &LineUp, window, cx| {
                reader.scroll_reading(1., false, window, cx)
            }))
            .on_action(cx.listener(|reader, _: &LineDown, window, cx| {
                reader.scroll_reading(-1., false, window, cx)
            }))
            .on_mouse_move(
                cx.listener(|reader, event, window, cx| reader.pointer_moved(event, window, cx)),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(Self::finish_pointer))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::finish_pointer))
            .on_action(cx.listener(Self::menu_action))
            .on_action(cx.listener(|reader, _: &crate::CopyOptions, window, cx| {
                if reader.picker.is_none() {
                    let size = window.viewport_size();
                    reader.show_selection_menu(
                        point(size.width * 0.5 - px(104.), size.height * 0.5 - px(50.)),
                        cx,
                    );
                    if let Some(menu) = &mut reader.selection_menu {
                        menu.active = Some(0);
                    }
                }
            }))
            .on_drop(cx.listener(|reader, files: &ExternalPaths, window, cx| {
                reader.open_books(files.paths().iter().cloned(), window, cx);
            }))
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .bg(rgb(colors.paper))
            .text_color(rgb(colors.ink))
            .font_family(self.settings.interface_font.clone())
            .text_size(colors.ui_px(13.))
            .children(
                self.book()
                    .filter(|_| !focus)
                    .map(|book| self.toolbar(book, colors, docked, cx)),
            )
            .children(self.error.as_ref().map(|message| {
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_4()
                    .py_2()
                    .bg(rgb(colors.error_background))
                    .text_color(rgb(colors.error_text))
                    .child(message.clone())
                    .child(button(
                        colors,
                        "dismiss",
                        "Dismiss",
                        true,
                        false,
                        cx.listener(|reader, _, _, cx| {
                            reader.error = None;
                            cx.notify();
                        }),
                    ))
            }))
            .children(
                self.book()
                    .filter(|_| !focus)
                    .map(|book| self.study_bar(book, colors, cx)),
            )
            .child(body)
            .children(
                self.diagram
                    .as_ref()
                    .map(|(pic, zoom)| self.image_viewer(pic, *zoom, window, colors, cx)),
            )
            .when_some(self.selection_menu, |el, menu| {
                // A two-finger click can send trailing scroll events. Keep the
                // page still and let an outside click dismiss only the menu.
                el.child(div().absolute().inset_0().occlude())
                    .child(self.selection_popup(menu, colors, cx))
            })
            .children(self.picker.clone())
    }
}

impl Reader {
    fn toolbar(
        &self,
        book: &Book,
        colors: Colors,
        docked: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let shown = if docked {
            self.settings.sidebar_visible
        } else {
            self.contents_overlay
        };
        let shortcut = self.settings.shortcut("contents");
        let label = if shown {
            "Hide contents"
        } else {
            "Show contents"
        };
        div()
            .h(px(50.))
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .px_3()
            .border_b_1()
            .border_color(rgb(colors.border))
            .bg(rgb(colors.toolbar))
            .text_color(rgb(colors.toolbar_text))
            .child(
                div()
                    .id("sidebar")
                    .h(px(30.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .rounded_md()
                    .cursor_pointer()
                    .when(shown, |el| {
                        el.bg(rgb(colors.active)).text_color(rgb(colors.accent))
                    })
                    .hover(move |style| style.bg(rgb(colors.hover)))
                    .tooltip(move |_, cx| hint(colors, label.into(), cx))
                    .on_click(
                        cx.listener(move |reader, _, _, cx| reader.toggle_contents(docked, cx)),
                    )
                    .child(icon(
                        "sidebar",
                        17.,
                        if shown {
                            colors.accent
                        } else {
                            colors.toolbar_text
                        },
                    ))
                    .child("Contents")
                    .child(
                        div()
                            .text_size(colors.ui_px(11.))
                            .text_color(rgb(colors.muted))
                            .child(shortcut),
                    ),
            )
            .child(
                div()
                    .id("library")
                    .h(px(30.))
                    .flex_none()
                    .flex()
                    .gap_2()
                    .px_2()
                    .items_center()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(move |style| style.bg(rgb(colors.hover)))
                    .on_click(cx.listener(|reader, _, window, cx| reader.toggle_picker(window, cx)))
                    .child(icon("search", 16., colors.muted))
                    .child("Library"),
            )
            .child(div().mx_2().w(px(1.)).h(px(18.)).bg(rgb(colors.border)))
            .child(self.tab_strip(colors, cx))
            .child(tool(
                colors,
                "folder",
                format!("Open book   {}", self.settings.shortcut("open")),
                !self.opening,
                false,
                cx.listener(|reader, _, window, cx| reader.pick(window, cx)),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_none()
                    .mx_2()
                    .rounded_lg()
                    .bg(rgb(colors.paper))
                    .text_color(rgb(colors.ink))
                    .border_1()
                    .border_color(rgb(colors.border))
                    .child(tool(
                        colors,
                        "minus",
                        format!("Zoom out   {}", self.settings.shortcut("zoom-out")),
                        book.zoom > MIN_ZOOM,
                        false,
                        cx.listener(|reader, _, _, cx| reader.change_zoom(reader.zoom() - 10, cx)),
                    ))
                    .child(
                        button(
                            colors,
                            "zoom-reset",
                            format!("{}%", book.zoom),
                            true,
                            false,
                            cx.listener(|reader, _, _, cx| reader.change_zoom(100, cx)),
                        )
                        .h(px(28.))
                        .w(px(48.))
                        .px_0()
                        .text_size(colors.ui_px(12.)),
                    )
                    .child(tool(
                        colors,
                        "plus",
                        format!("Zoom in   {}", self.settings.shortcut("zoom-in")),
                        book.zoom < MAX_ZOOM,
                        false,
                        cx.listener(|reader, _, _, cx| reader.change_zoom(reader.zoom() + 10, cx)),
                    ))
                    .id("zoom-controls"),
            )
            .child(self.settings_button(colors, cx))
    }

    fn settings_button(&self, colors: Colors, cx: &mut Context<Self>) -> impl IntoElement {
        tool(
            colors,
            "settings",
            format!("Settings   {}", self.settings.shortcut("settings")),
            true,
            false,
            cx.listener(|reader, _, _, cx| reader.show_preferences(cx)),
        )
    }

    fn move_dragged_tab(
        &mut self,
        source: &std::sync::Arc<crate::Source>,
        x: gpui::Pixels,
        cx: &mut Context<Self>,
    ) {
        let Some(from) = self
            .tabs
            .iter()
            .position(|b| std::sync::Arc::ptr_eq(&b.source, source))
        else {
            return;
        };
        // Child bounds exclude the strip's scroll offset and the split-off tab.
        let x = x - self.tabs_scroll.offset().x;
        let target = (0..self.tabs.len())
            .filter(|&i| self.split.is_none_or(|panes| panes[1] != i))
            .enumerate()
            .filter_map(|(slot, i)| {
                let bounds = self.tabs_scroll.bounds_for_item(slot)?;
                Some(((bounds.center().x - x).abs(), i))
            })
            .min_by(|a, b| f32::from(a.0).total_cmp(&f32::from(b.0)));
        if let Some((_, to)) = target {
            self.reorder_tab(from, to, cx);
        }
    }

    fn tab_strip(&self, colors: Colors, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("book-tabs")
            .track_scroll(&self.tabs_scroll)
            .on_drag_move(
                cx.listener(|reader, event: &gpui::DragMoveEvent<DraggedTab>, _, cx| {
                    let pos = event.event.position;
                    if event.bounds.contains(&pos) {
                        let source = event.drag(cx).0.clone();
                        reader.move_dragged_tab(&source, pos.x, cx);
                    }
                }),
            )
            .on_drop(cx.listener(|reader, dragged: &DraggedTab, window, cx| {
                reader.move_dragged_tab(&dragged.0, window.mouse_position().x, cx);
            }))
            .overflow_x_scroll()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap_1()
            .px_1()
            .h_full()
            .children(
                self.tabs
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| self.split.is_none_or(|panes| panes[1] != *index))
                    .map(|(index, book)| {
                        let active = index == self.active_tab;
                        let face = TabFace {
                            family: self.settings.interface_font.clone(),
                            colors,
                            title: book.title.clone(),
                            pdf: book.source.is_pdf(),
                            active,
                        };
                        face.element()
                            .id(("book-tab", index))
                            .when(active, |tab| {
                                tab.bg(rgb(colors.tab))
                                    .text_color(rgb(colors.tab_text))
                                    .shadow_sm()
                                    .font_weight(FontWeight::MEDIUM)
                            })
                            .when(!active, |tab| {
                                tab.text_color(rgb(colors.tab_inactive))
                                    .hover(move |style| style.bg(rgb(colors.hover)))
                            })
                            .on_drag(DraggedTab(book.source.clone()), move |_, _, _, cx| {
                                cx.new(|_| face.clone())
                            })
                            .drag_over::<DraggedTab>(|style, _, _, _| style.opacity(0.25))
                            .cursor_pointer()
                            .on_click(cx.listener(move |reader, _, window, cx| {
                                reader.select_tab(index, window, cx)
                            }))
                            .child(
                                div()
                                    .id("close-tab")
                                    .flex_none()
                                    .size(px(23.))
                                    .rounded_md()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .hover(move |style| style.bg(rgb(colors.hover)))
                                    .cursor_pointer()
                                    .child(icon("close", 13., colors.muted))
                                    .on_click(cx.listener(move |reader, _, window, cx| {
                                        cx.stop_propagation();
                                        reader.close_tab(index, window, cx);
                                    })),
                            )
                    }),
            )
    }

    fn welcome(&self, height: f32, colors: Colors, cx: &mut Context<Self>) -> AnyElement {
        let art_height = (height * 0.3).clamp(112., 240.);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .h(px(50.))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .items_center()
                    .pr_3()
                    .child(self.settings_button(colors, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .pb_10()
                    .child(
                        img(gpui::ImageSource::Resource(gpui::Resource::Embedded(
                            "welcome.png".into(),
                        )))
                        .w(px(art_height * 1.5))
                        .h(px(art_height))
                        .object_fit(ObjectFit::Contain),
                    )
                    .child(
                        div()
                            .mt_3()
                            .font_family(self.settings.book_font.clone())
                            .text_size(px(42.))
                            .line_height(px(54.))
                            .child("Book Reader"),
                    )
                    .child(
                        div()
                            .mt_1()
                            .text_size(colors.ui_px(14.))
                            .text_color(rgb(colors.muted))
                            .child(if self.opening {
                                "Opening book…"
                            } else {
                                "Drop an EPUB, FB2, FB2.ZIP, PDF, DjVu, MD, or TXT file here."
                            }),
                    )
                    .child(
                        div()
                            .mt_7()
                            .flex()
                            .gap_3()
                            .child(welcome_action(
                                colors,
                                "folder",
                                "Open Book",
                                self.settings.shortcut("open"),
                                !self.opening,
                                cx.listener(|reader, _, window, cx| reader.pick(window, cx)),
                            ))
                            .child(welcome_action(
                                colors,
                                "search",
                                "Library",
                                self.settings.shortcut("library"),
                                !self.opening,
                                cx.listener(|reader, _, window, cx| {
                                    reader.toggle_picker(window, cx)
                                }),
                            ))
                            .child(welcome_action(
                                colors,
                                "history",
                                "History",
                                String::new(),
                                !self.opening,
                                cx.listener(|reader, _, window, cx| {
                                    reader.show_history(window, cx)
                                }),
                            )),
                    ),
            )
            .into_any_element()
    }

    fn sidebar_divider(
        &self,
        width: f32,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id("resize-contents")
            .w(px(6.))
            .h_full()
            .flex_none()
            .flex()
            .justify_center()
            .bg(rgb(colors.sidebar))
            .cursor(CursorStyle::ResizeLeftRight)
            .hover(move |style| style.bg(rgb(colors.active)))
            .when(self.resizing.is_some(), |el| el.bg(rgb(colors.active)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |reader, event: &gpui::MouseDownEvent, _, cx| {
                    reader.resizing = Some((event.position.x, width));
                    cx.notify();
                }),
            )
            .child(div().w(px(1.)).h_full().bg(rgb(colors.border)))
    }

    fn book_details(&self, book: &Book, width: f32, colors: Colors) -> impl IntoElement {
        let title = book.title.clone();
        let cover = book.source.cover();
        let details = div()
            .id("book-info")
            .flex_none()
            .flex()
            .gap_3()
            .items_center()
            .mx_4()
            .py_5()
            .border_b_1()
            .border_color(rgb(colors.border))
            .tooltip(move |_, cx| hint(colors, title.clone(), cx));
        let details = if width < 188. {
            details
        } else if let Some(cover) = cover {
            details.child(
                img(cover.image.clone())
                    .w(px(39.))
                    .h(px(55.))
                    .flex_none()
                    .object_fit(ObjectFit::Contain),
            )
        } else {
            details.child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(38.))
                    .h(px(50.))
                    .rounded_md()
                    .shadow_sm()
                    .bg(rgb(colors.primary))
                    .border_l_2()
                    .border_color(rgb(colors.muted))
                    .child(icon(
                        if book.source.is_pdf() { "file" } else { "book" },
                        20.,
                        colors.primary_text,
                    )),
            )
        };
        details.child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(colors.ui_px(15.))
                        .line_height(colors.ui_px(19.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_clamp(2)
                        .child(book.title.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(colors.ui_px(12.))
                        .text_color(rgb(colors.muted))
                        .child(if book.subtitle.is_empty() {
                            crate::formats::format(&book.path)
                                .unwrap_or_default()
                                .into()
                        } else {
                            book.subtitle.clone()
                        }),
                ),
        )
    }

    fn sidebar(
        &self,
        book: &Book,
        width: f32,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let current = book.contents_row;
        let source = book.source.clone();
        let previews = book.sidebar.previews;
        let rows = book.sidebar.rows.clone().filter(|_| !previews);
        let pages_only = source.is_pdf() && rows.is_none();
        let count = rows
            .as_ref()
            .map_or_else(|| source.len(), |rows| rows.len());
        let loading = book.loading;
        div()
            .w(px(width))
            .flex_none()
            .flex()
            .flex_col()
            .bg(rgb(colors.sidebar))
            .text_color(rgb(colors.sidebar_text))
            .child(self.book_details(book, width, colors))
            .child(
                div()
                    .px_2()
                    .pt_5()
                    .pb_2()
                    .text_size(colors.ui_px(11.))
                    .flex()
                    .justify_between()
                    .items_center()
                    .text_color(rgb(colors.muted))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(
                        if book.sidebar.detecting {
                            "SCANNING"
                        } else if pages_only {
                            "PAGES"
                        } else if source.outline().is_some_and(|o| o.generated) {
                            "DETECTED"
                        } else {
                            "CONTENTS"
                        },
                    ))
                    .when(source.is_pdf(), |el| {
                        el.child(
                            button(
                                colors,
                                "page-previews",
                                if previews {
                                    if source.outline().is_some() {
                                        "Contents"
                                    } else {
                                        "List"
                                    }
                                } else {
                                    "Previews"
                                },
                                true,
                                previews,
                                cx.listener(|reader, _, _, cx| reader.toggle_previews(cx)),
                            )
                            .h(px(24.)),
                        )
                    })
                    .when(!source.is_pdf(), |el| el.child(count.to_string())),
            )
            .child(
                uniform_list(
                    if previews {
                        "page-thumbnails"
                    } else {
                        "contents-list"
                    },
                    count,
                    cx.processor(move |reader, range: std::ops::Range<usize>, window, cx| {
                        if previews {
                            reader.thumbnails(range.clone(), window, cx);
                        }
                        range
                            .map(|index| {
                                let active = Some(index) == current;
                                if previews {
                                    let picture = reader.tabs[reader.active_tab]
                                        .sidebar
                                        .images
                                        .get(&index)
                                        .and_then(Option::as_ref);
                                    return div().h(px(150.)).px_2().py_1().child(
                                        div()
                                            .id(("preview", index))
                                            .rounded_md()
                                            .size_full()
                                            .flex()
                                            .flex_col()
                                            .items_center()
                                            .justify_center()
                                            .gap_1()
                                            .when(active, |row| row.bg(rgb(colors.chapter)))
                                            .cursor_pointer()
                                            .hover(move |s| s.bg(rgb(colors.hover)))
                                            .on_click(cx.listener(move |r, _, w, cx| {
                                                r.jump_pdf(index, 0., w, cx)
                                            }))
                                            .child(
                                                div()
                                                    .w(px((width - 30.).min(115.)))
                                                    .h(px(112.))
                                                    .children(picture.map(|pic| {
                                                        img(pic.image.clone())
                                                            .size_full()
                                                            .object_fit(ObjectFit::Contain)
                                                    })),
                                            )
                                            .child(source.label(index)),
                                    );
                                }
                                let target = rows.as_ref().map_or(index, |rows| rows[index]);
                                let chapter = source.outline().map(|o| &o.chapters[target]);
                                let group = chapter.is_some_and(|c| {
                                    source
                                        .outline()
                                        .unwrap()
                                        .chapters
                                        .get(target + 1)
                                        .is_some_and(|next| next.depth > c.depth)
                                });
                                let folded = reader.tabs[reader.active_tab]
                                    .sidebar
                                    .folded
                                    .contains(&target);
                                let indent = chapter.map_or(0., |c| c.depth.min(4) as f32 * 10.);
                                let label = chapter
                                    .map_or_else(|| source.label(index), |c| c.title.clone());
                                let full_label = label.clone();
                                div()
                                    .h(colors.ui_px(if pages_only { 36. } else { 44. }))
                                    .px_2()
                                    .py(px(2.))
                                    .child(
                                        div()
                                            .id(index)
                                            .tooltip(move |_, cx| {
                                                hint(colors, full_label.clone(), cx)
                                            })
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .h_full()
                                            .pl(px(12. + indent))
                                            .pr_3()
                                            .rounded_md()
                                            .when(active, |row| {
                                                row.bg(rgb(colors.chapter))
                                                    .text_color(rgb(colors.chapter_text))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                            })
                                            .when(
                                                (!active || chapter.is_some()) && !loading,
                                                |row| {
                                                    row.cursor_pointer()
                                                        .hover(move |style| {
                                                            style.bg(rgb(colors.hover))
                                                        })
                                                        .on_click(cx.listener(
                                                            move |reader, _, window, cx| {
                                                                reader.go_to_contents(
                                                                    target, window, cx,
                                                                );
                                                            },
                                                        ))
                                                },
                                            )
                                            .children(group.then(|| {
                                                div()
                                                    .id(("fold", target))
                                                    .size(px(16.))
                                                    .flex_none()
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |r, _, _, cx| {
                                                        cx.stop_propagation();
                                                        r.fold(target, cx);
                                                    }))
                                                    .child(icon(
                                                        if folded { "right" } else { "down" },
                                                        15.,
                                                        colors.muted,
                                                    ))
                                            }))
                                            .children((!source.is_pdf()).then(|| {
                                                div()
                                                    .w(px(20.))
                                                    .flex_none()
                                                    .text_size(colors.ui_px(11.))
                                                    .text_color(rgb(colors.muted))
                                                    .child((index + 1).to_string())
                                            }))
                                            .child(if pages_only {
                                                div().truncate().child(label).into_any_element()
                                            } else {
                                                // Outer padding, row padding, number and gap.
                                                chapter_label(
                                                    label,
                                                    width
                                                        - 16.
                                                        - 24.
                                                        - if chapter.is_some() {
                                                            36. + indent
                                                                + if group { 24. } else { 0. }
                                                        } else {
                                                            28.
                                                        },
                                                    active,
                                                    reader.settings.interface_font.clone(),
                                                    colors,
                                                    cx,
                                                )
                                                .into_any_element()
                                            })
                                            .children(chapter.map(|c| {
                                                div()
                                                    .flex_none()
                                                    .text_size(colors.ui_px(11.))
                                                    .text_color(rgb(colors.muted))
                                                    .child((c.page + 1).to_string())
                                            })),
                                    )
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(book.contents_scroll.clone())
                .flex_1()
                .min_h_0(),
            )
    }

    fn reading_view(
        &self,
        tab: usize,
        width: f32,
        colors: Colors,
        geometry: &mut Geometry,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let book = &self.tabs[tab];
        let selection = self.selection.filter(|_| self.active_tab == tab);
        let scale = f32::from(book.zoom) / 100.;
        let pdf = book.source.is_pdf();
        let content =
            if let crate::Source::Pdf { pages, .. } = book.source.as_ref() {
                div()
                    .relative()
                    .flex_none()
                    .w(px(book.pdf_width.max(width)))
                    .h(px(pages.top(pages.len(), book.pdf_width)))
                    .children(std::iter::once(&book.displayed).chain(&book.cache).map(
                        |displayed| {
                            render_pdf_page(book, displayed, pages, selection, geometry, colors)
                        },
                    ))
                    .into_any_element()
            } else {
                match &book.displayed.content {
                    Ok(Content::Epub(blocks)) => {
                        geometry.marks = book.marks(&book.displayed);
                        let style = BookStyle {
                            scale,
                            colors,
                            settings: &self.settings,
                        };
                        let column = width - (width * 0.13).clamp(36., 152.);
                        div()
                            .w(px(column))
                            .flex()
                            .flex_col()
                            .gap(px(16.))
                            .pt(px(40.))
                            .pb(px(82.))
                            .font_family(self.settings.book_font.clone())
                            .children(blocks.iter().enumerate().map(|(index, block)| {
                                render_block(
                                    block,
                                    Location(index, 0),
                                    column,
                                    &style,
                                    selection,
                                    geometry,
                                )
                            }))
                            .into_any_element()
                    }
                    Ok(Content::Pdf(_)) => unreachable!(),
                    Err(error) => div()
                        .w_full()
                        .h_full()
                        .flex()
                        .justify_center()
                        .items_center()
                        .px_8()
                        .text_color(rgb(colors.muted))
                        .child(error.to_string())
                        .into_any_element(),
                }
            };
        div()
            .id(("reading-scroll", tab))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_scroll()
            .track_scroll(&book.scroll)
            .on_scroll_wheel(cx.listener(move |reader, _, _, cx| {
                reader.queue_tab_save(tab, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |reader, event: &gpui::MouseDownEvent, window, cx| {
                    if reader.active_tab != tab {
                        reader.select_tab(tab, window, cx);
                    }
                    reader.focus.focus(window);
                    reader.show_selection_menu(event.position, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |reader, event: &gpui::MouseDownEvent, window, cx| {
                    if reader.active_tab != tab {
                        reader.select_tab(tab, window, cx);
                    }
                    reader.focus.focus(window);
                    if pdf && !event.modifiers.control && !event.modifiers.shift {
                        if let Some(link) = reader.tabs[tab].link_at(event.position) {
                            reader.jump_pdf(link.page, link.offset, window, cx);
                            return;
                        }
                        let double = event.click_count == 2;
                        reader.pdf_click(tab, event.position, double, cx);
                        if double {
                            return;
                        }
                    }
                    let book = &reader.tabs[tab];
                    let image = book
                        .geometry
                        .pictures
                        .iter()
                        .find(|(_, bounds)| {
                            bounds.get().is_some_and(|b| b.contains(&event.position))
                        })
                        .map(|(pic, _)| pic);
                    if let Some(pic) = image {
                        reader.diagram = Some((pic.clone(), 100));
                        reader.clear_selection();
                        cx.notify();
                        return;
                    }
                    if event.modifiers.control {
                        reader.show_selection_menu(event.position, cx);
                    } else {
                        reader.update_selection(event.position, false, event.modifiers.shift, cx);
                    }
                }),
            )
            .when(pdf, |el| el.bg(rgb(colors.canvas)))
            .when(!pdf, |el| {
                el.bg(rgb(colors.epub)).text_color(rgb(colors.body))
            })
            .child(
                div()
                    .flex()
                    .min_w_full()
                    .min_h_full()
                    // Handle the edge before the parent applies its scroll delta.
                    .on_scroll_wheel(cx.listener(move |reader, event, window, cx| {
                        reader.wheel_reading(tab, event, window, cx);
                    }))
                    .when(!pdf, |el| el.justify_center())
                    .child(content),
            )
            .into_any_element()
    }

    fn selection_popup(
        &self,
        menu: crate::SelectionMenu,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        gpui::anchored()
            .position(menu.position)
            .snap_to_window_with_margin(px(8.))
            .child(
                div()
                    .id("selection-menu")
                    .occlude()
                    .w(px(208.))
                    .p_1()
                    .border_1()
                    .border_color(rgb(colors.border))
                    .rounded_lg()
                    .bg(rgb(colors.dialog))
                    .text_color(rgb(colors.dialog_text))
                    .shadow_lg()
                    .on_mouse_down_out(cx.listener(|reader, _, _, cx| {
                        reader.selection_menu = None;
                        cx.notify();
                    }))
                    .children(crate::COPY_OPTIONS.into_iter().enumerate().map(
                        |(index, (label, format))| {
                            div()
                                .id(label)
                                .flex()
                                .items_center()
                                .justify_between()
                                .h(px(30.))
                                .px_3()
                                .rounded_md()
                                .cursor_pointer()
                                .hover(move |el| {
                                    el.bg(rgb(colors.active)).text_color(rgb(colors.accent))
                                })
                                .when(menu.active == Some(index), |el| {
                                    el.bg(rgb(colors.active)).text_color(rgb(colors.accent))
                                })
                                .child(label)
                                .when(matches!(format, CopyFormat::Plain), |el| {
                                    el.child(
                                        div()
                                            .text_color(rgb(colors.muted))
                                            .child(self.settings.shortcut("copy")),
                                    )
                                })
                                .on_click(cx.listener(move |reader, _, window, cx| {
                                    reader.selection_action(format, window, cx)
                                }))
                        },
                    )),
            )
    }

    fn footer(
        &self,
        tab: usize,
        colors: Colors,
        geometry: &Geometry,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let book = &self.tabs[tab];
        let track = geometry.track.clone();
        let index = self
            .seeking
            .filter(|_| self.active_tab == tab)
            .unwrap_or(book.displayed.index);
        let total = book.source.len();
        let unit = if book.source.is_pdf() {
            "Page"
        } else {
            "Section"
        };
        let position = if self.opening {
            "Opening…".to_owned()
        } else if book.loading {
            "Loading…".to_owned()
        } else {
            format!("{unit} {} of {total}", index + 1)
        };
        let progress = if total > 1 {
            index as f32 / (total - 1) as f32
        } else {
            1.
        };
        div()
            .h(px(FOOTER))
            .flex_none()
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .border_t_1()
            .border_color(rgb(colors.border))
            .bg(rgb(colors.footer))
            .child(tool(
                colors,
                "left",
                format!("Previous   {}", self.settings.shortcut("previous")),
                index > 0 && !book.loading,
                false,
                cx.listener(move |reader, _, window, cx| {
                    reader.select_tab(tab, window, cx);
                    reader.move_by(-1, window, cx)
                }),
            ))
            .child(
                div()
                    .id("progress")
                    .flex_1()
                    .min_w_0()
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .when(total > 1 && !book.loading, |el| {
                        el.cursor_pointer()
                            .tooltip(move |_, cx| hint(colors, "Click or drag to jump".into(), cx))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(
                                    move |reader, event: &gpui::MouseDownEvent, window, cx| {
                                        reader.select_tab(tab, window, cx);
                                        reader.seek_to_pointer(event.position.x, cx);
                                    },
                                ),
                            )
                    })
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(4.))
                            .rounded_full()
                            .bg(rgb(colors.track))
                            .child(
                                canvas(
                                    move |bounds, _, _| track.set(Some(bounds)),
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                            .child(
                                div()
                                    .rounded_full()
                                    .h_full()
                                    .w(gpui::relative(progress))
                                    .bg(rgb(colors.progress)),
                            )
                            .when(total > 1, |el| {
                                el.child(
                                    div()
                                        .absolute()
                                        .left(gpui::relative(progress))
                                        .ml(px(-5.))
                                        .top(px(-3.))
                                        .size(px(10.))
                                        .rounded_full()
                                        .bg(rgb(colors.progress)),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(colors.ui_px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(colors.footer_text))
                    .min_w(px(if total > 99 { 124. } else { 100. }))
                    .text_right()
                    .child(position),
            )
            .child(tool(
                colors,
                "right",
                format!("Next   {}", self.settings.shortcut("next")),
                index + 1 < total && !book.loading,
                false,
                cx.listener(move |reader, _, window, cx| {
                    reader.select_tab(tab, window, cx);
                    reader.move_by(1, window, cx)
                }),
            ))
    }
}

struct DraggedTab(std::sync::Arc<crate::Source>);

#[derive(Clone)]
struct TabFace {
    family: SharedString,
    colors: Colors,
    title: SharedString,
    pdf: bool,
    active: bool,
}

impl TabFace {
    fn element(&self) -> gpui::Div {
        div()
            .h(px(33.))
            .w(px(196.))
            .max_w_full()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .pl_3()
            .pr_1()
            .rounded_lg()
            .child(icon(
                if self.pdf { "file" } else { "book" },
                16.,
                if self.active {
                    self.colors.accent
                } else {
                    self.colors.tab_inactive
                },
            ))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .child(self.title.clone()),
            )
    }
}

impl Render for TabFace {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.element()
            .font_family(self.family.clone())
            .bg(rgb(self.colors.tab))
            .text_color(rgb(self.colors.tab_text))
            .text_size(self.colors.ui_px(13.))
            .shadow_md()
            .child(
                div()
                    .size(px(23.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("close", 13., self.colors.tab_inactive)),
            )
    }
}

struct Hint(Colors, SharedString);

impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .shadow_md()
            .px_2()
            .py_1()
            .max_w(px(360.))
            .bg(rgb(self.0.ink))
            .text_color(rgb(self.0.paper))
            .text_size(self.0.ui_px(12.))
            .child(self.1.clone())
    }
}

fn hint(colors: Colors, text: SharedString, cx: &mut App) -> gpui::AnyView {
    cx.new(|_| Hint(colors, text)).into()
}

fn tool(
    colors: Colors,
    name: &'static str,
    label: impl Into<SharedString>,
    enabled: bool,
    active: bool,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let label = label.into();
    div()
        .id(name)
        .size(px(29.))
        .rounded_md()
        .flex()
        .flex_none()
        .justify_center()
        .items_center()
        .tooltip(move |_, cx| hint(colors, label.clone(), cx))
        .when(active, |el| el.bg(rgb(colors.active)))
        .when(enabled, |el| {
            el.cursor_pointer()
                .hover(move |s| s.bg(rgb(colors.hover)))
                .on_click(handler)
        })
        .when(!enabled, |el| el.opacity(0.35))
        .child(icon(
            name,
            17.,
            if active { colors.accent } else { colors.ink },
        ))
}

fn welcome_action(
    colors: Colors,
    name: &'static str,
    label: &'static str,
    shortcut: String,
    enabled: bool,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let primary = name == "folder";
    let ink = if primary {
        colors.primary_text
    } else {
        colors.ink
    };
    div()
        .id(name)
        .flex()
        .items_center()
        .gap_2()
        .h(px(42.))
        .px_4()
        .rounded_lg()
        .border_1()
        .shadow_sm()
        .border_color(rgb(if primary {
            colors.primary
        } else {
            colors.border
        }))
        .bg(rgb(if primary {
            colors.primary
        } else {
            colors.paper
        }))
        .text_color(rgb(ink))
        .text_size(colors.ui_px(14.))
        .font_weight(FontWeight::MEDIUM)
        .when(enabled, |el| {
            el.cursor_pointer()
                .hover(move |s| {
                    if primary {
                        s.opacity(0.87)
                    } else {
                        s.bg(rgb(colors.hover))
                    }
                })
                .on_click(handler)
        })
        .when(!enabled, |el| el.opacity(0.5))
        .child(icon(name, 17., ink))
        .child(label)
        .when(!shortcut.is_empty(), |el| {
            el.child(
                div()
                    .ml_2()
                    .text_size(colors.ui_px(12.))
                    .opacity(0.75)
                    .child(shortcut),
            )
        })
}

pub(crate) fn button(
    colors: Colors,
    id: &'static str,
    label: impl Into<SharedString>,
    enabled: bool,
    active: bool,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl Styled + IntoElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .min_w(px(34.))
        .h(px(32.))
        .px_2()
        .rounded_md()
        .font_weight(FontWeight::MEDIUM)
        .when(active, |element| {
            element
                .bg(rgb(colors.active))
                .text_color(rgb(colors.accent))
        })
        .when(enabled, |element| {
            element
                .cursor_pointer()
                .hover(move |style| style.bg(rgb(colors.hover)))
                .on_click(handler)
        })
        .when(!enabled, |element| element.text_color(rgb(colors.disabled)))
        .child(label.into())
}

fn render_pdf_page(
    book: &Book,
    displayed: &crate::Displayed,
    pages: &crate::pdf::Layout,
    selection: Option<Selection>,
    geometry: &mut Geometry,
    colors: Colors,
) -> gpui::Div {
    let top = pages.top(displayed.index, book.pdf_width);
    let page = match &displayed.content {
        Ok(Content::Pdf(page)) => page,
        Err(error) => {
            return div().absolute().top(px(top)).child(error.to_string());
        }
        _ => unreachable!(),
    };
    let picture = &page.picture;
    let trim = book.trim_for(displayed.index);
    let page_width = book.pdf_width / (1. - trim.removed);
    let page_height = page_width * picture.height / picture.width;
    let mut fills = Vec::new();
    if let Some(text) = &page.text {
        for mark in &book.marks(displayed) {
            let range = mark.range(0, text.content.len());
            fills.extend(
                text.selection_rectangles(range, picture.width, picture.height)
                    .into_iter()
                    .map(|rect| (rect, (colors.highlight << 8) | 0x66)),
            );
        }
    }
    let geometry = geometry.pdf.entry(displayed.index).or_default().clone();
    let rectangles = page
        .text
        .as_ref()
        .zip(selection.zip(displayed.index.checked_sub(book.displayed.index)))
        .map(|(text, (selection, offset))| {
            let range = selection.range(offset, text.content.len());
            text.selection_rectangles(range, picture.width, picture.height)
        })
        .unwrap_or_default();
    fills.extend(
        rectangles
            .into_iter()
            .map(|rect| (rect, (colors.pdf_selection << 8) | 0x70)),
    );
    let selection_overlay = canvas(
        move |bounds, _, _| geometry.set(Some(bounds)),
        move |bounds, (), window, _| {
            for ([x, y, right, bottom], color) in fills {
                let origin = bounds.origin + point(bounds.size.width * x, bounds.size.height * y);
                let extent = size(
                    bounds.size.width * (right - x),
                    bounds.size.height * (bottom - y),
                );
                window.paint_quad(fill(Bounds::new(origin, extent), rgba(color)));
            }
        },
    )
    .absolute()
    .inset_0();
    div()
        .absolute()
        .top(px(top))
        .w_full()
        .py(px(12.))
        .flex()
        .flex_none()
        .justify_center()
        .child(
            div()
                .relative()
                .flex_none()
                .shadow_md()
                .bg(rgb(0xffffff))
                .w(px(book.pdf_width))
                .h(px(page_height * (1. - trim.removed)))
                .overflow_hidden()
                .child(
                    div()
                        .absolute()
                        .left(px(-trim.left * page_width))
                        .top(px(-trim.top * page_height))
                        .w(px(page_width))
                        .h(px(page_height))
                        .when(page.text.is_some(), |el| el.cursor(CursorStyle::IBeam))
                        .child(picture_element(picture, page_width))
                        .child(selection_overlay)
                        .children(page.links.iter().enumerate().map(|(i, link)| {
                            let [l, t, r, b] = link.rect;
                            let label = format!("Go to page {}", link.page + 1);
                            div()
                                .id(("pdf-link", i))
                                .absolute()
                                .left(gpui::relative(l))
                                .top(gpui::relative(t))
                                .w(gpui::relative(r - l))
                                .h(gpui::relative(b - t))
                                .cursor_pointer()
                                .hover(move |style| style.bg(rgba((colors.pdf_link << 8) | 0x32)))
                                .tooltip(move |_, cx| hint(colors, label.clone().into(), cx))
                        })),
                ),
        )
}

fn picture_element(picture: &Picture, width: f32) -> impl IntoElement {
    img(picture.image.clone())
        .w(px(width))
        .h(px(width * picture.height / picture.width))
        .flex_none()
        .object_fit(ObjectFit::Contain)
}

struct BookStyle<'a> {
    scale: f32,
    colors: Colors,
    settings: &'a crate::settings::Settings,
}

fn render_block(
    block: &Block,
    Location(index, base): Location,
    column: f32,
    style: &BookStyle<'_>,
    selection: Option<Selection>,
    geometry: &mut Geometry,
) -> AnyElement {
    let scale = style.scale;
    let colors = style.colors;
    let book_size = f32::from(style.settings.book_font_size) * scale;
    match block {
        Block::Text {
            kind,
            text,
            emphasis,
            list,
            line_numbers,
        } => {
            let font_size = match *kind {
                TextKind::Heading(1) => book_size * 2.,
                TextKind::Heading(2) => book_size * 30. / 19.,
                TextKind::Heading(_) => book_size * 24. / 19.,
                TextKind::Preformatted => f32::from(style.settings.code_font_size) * scale,
                TextKind::Caption => book_size * 15. / 19.,
                _ => book_size,
            };
            let spacing = match *kind {
                TextKind::Heading(_) => 1.18,
                TextKind::Caption => 1.4,
                TextKind::Preformatted => 1.6,
                _ => style.settings.book_line_spacing,
            };
            let range = selection.map_or(0..0, |selection| {
                let range = selection.range(index, base + text.len());
                range.start.saturating_sub(base)..range.end.saturating_sub(base)
            });
            let marks = geometry
                .marks
                .iter()
                .map(|mark| {
                    let r = mark.range(index, base + text.len());
                    r.start.saturating_sub(base)..r.end.saturating_sub(base)
                })
                .filter(|r| !r.is_empty())
                .collect::<Vec<_>>();
            let styled = StyledText::new(text.clone())
                .with_highlights(highlights(emphasis, range, &marks, colors));
            geometry
                .text
                .push((Location(index, base), styled.layout().clone()));
            let body = div()
                .w_full()
                .text_size(px(font_size))
                .line_height(px(font_size * spacing))
                .when(matches!(kind, TextKind::Heading(_)), |el| {
                    el.text_color(rgb(colors.heading))
                        .mt_3()
                        .mb_1()
                        .font_weight(FontWeight::BOLD)
                })
                .when(*kind == TextKind::Caption, |el| {
                    el.font_family(style.settings.interface_font.clone())
                        .text_color(rgb(colors.caption))
                })
                .when(*kind == TextKind::Quote, |el| {
                    el.pl_4()
                        .border_l_2()
                        .border_color(rgb(colors.accent))
                        .italic()
                        .text_color(rgb(colors.quote))
                });
            let body = if *kind == TextKind::Preformatted {
                let code = text.clone();
                body.id(("code-block", index))
                    .font_family(style.settings.code_font.clone())
                    .p_4()
                    .border_1()
                    .border_color(rgb(colors.border))
                    .rounded_lg()
                    .bg(rgb(colors.code))
                    .text_color(rgb(colors.code_text))
                    .flex()
                    .items_start()
                    .gap_3()
                    .whitespace_nowrap()
                    .children(line_numbers.as_ref().map(|numbers| {
                        div()
                            .flex_none()
                            .text_right()
                            .text_color(rgb(colors.muted))
                            .child(numbers.clone())
                    }))
                    .child(
                        div()
                            .id("code-scroll")
                            .flex_1()
                            .min_w_0()
                            .overflow_x_scroll()
                            .cursor(CursorStyle::IBeam)
                            .child(styled),
                    )
                    .child(
                        div()
                            .flex_none()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(
                                button(
                                    colors,
                                    "copy-code",
                                    "Copy",
                                    true,
                                    false,
                                    move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            code.to_string(),
                                        ));
                                    },
                                )
                                .h(px(24.))
                                .font_family(style.settings.interface_font.clone())
                                .text_size(colors.ui_px(12.))
                                .text_color(rgb(colors.accent))
                                .bg(rgb(colors.paper)),
                            ),
                    )
                    .into_any_element()
            } else {
                body.cursor(CursorStyle::IBeam)
                    .child(styled)
                    .into_any_element()
            };
            with_list_marker(body, list.as_ref(), column, font_size, spacing)
        }
        Block::Picture(picture, list) => {
            let font_size = book_size;
            let available = list.as_ref().map_or(column, |list| {
                let (indent, marker) = list_dimensions(list, column, font_size);
                column - indent - marker
            });
            let width = (picture.width / 1.35)
                .min(available)
                .min(720. * picture.width / picture.height);
            let bounds = std::rc::Rc::new(std::cell::Cell::new(None));
            geometry.pictures.push((picture.clone(), bounds.clone()));
            let body = div().w_full().my_2().flex().justify_center().child(
                div()
                    .relative()
                    .cursor_pointer()
                    .child(picture_element(picture, width))
                    .child(
                        canvas(move |b, _, _| bounds.set(Some(b)), |_, (), _, _| {})
                            .absolute()
                            .inset_0(),
                    ),
            );
            with_list_marker(
                body,
                list.as_ref(),
                column,
                font_size,
                style.settings.book_line_spacing,
            )
        }
        Block::Table(table, list) => {
            let font_size = book_size;
            let available = list.as_ref().map_or(column, |list| {
                let (indent, marker) = list_dimensions(list, column, font_size);
                column - indent - marker
            });
            let columns = f32::from(table.columns);
            let width = available.max(columns * 132. * scale);
            let grid = div()
                .grid()
                .grid_cols(table.columns)
                .w(px(width))
                .font_family(style.settings.interface_font.clone())
                .border_t_1()
                .border_l_1()
                .border_color(rgb(colors.border))
                .children(table.cells.iter().enumerate().map(|(i, cell)| {
                    let span = f32::from(cell.column.end - cell.column.start);
                    let inner = (width - 1.) * span / columns - 25.;
                    let mut offset = base + cell.offset;
                    div()
                        .id(("table-cell", i))
                        .row_start(cell.row.start)
                        .row_end(cell.row.end)
                        .col_start(cell.column.start)
                        .col_end(cell.column.end)
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .px_3()
                        .py_2()
                        .border_b_1()
                        .border_r_1()
                        .border_color(rgb(colors.border))
                        .bg(rgb(colors.epub))
                        .when(cell.header, |el| {
                            el.bg(rgb(colors.table_header))
                                .font_weight(FontWeight::SEMIBOLD)
                        })
                        .children(cell.blocks.iter().map(|child| {
                            let element = render_block(
                                child,
                                Location(index, offset),
                                inner,
                                style,
                                selection,
                                geometry,
                            );
                            if let Some(text) = child.text() {
                                offset += text.len() + 1;
                            }
                            element
                        }))
                }));
            let body = div()
                .id(("table", index))
                .w_full()
                .overflow_x_scroll()
                .child(grid);
            with_list_marker(
                body,
                list.as_ref(),
                column,
                font_size,
                style.settings.book_line_spacing,
            )
        }
        Block::Rule => div()
            .w(px(75.))
            .mx_auto()
            .my_3()
            .h(px(1.))
            .bg(rgb(colors.border))
            .into_any_element(),
    }
}

fn list_dimensions(list: &ListPlacement, width: f32, font_size: f32) -> (f32, f32) {
    let indent = (12. + list.depth as f32 * font_size * 1.4).min(width * 0.35);
    let marker = font_size * if list.ordered { 2.5 } else { 1.2 };
    (indent, marker)
}

fn with_list_marker(
    body: impl IntoElement,
    list: Option<&ListPlacement>,
    column: f32,
    font_size: f32,
    spacing: f32,
) -> AnyElement {
    let Some(list) = list else {
        return body.into_any_element();
    };
    let (indent, marker) = list_dimensions(list, column, font_size);
    div()
        .w_full()
        .pl(px(indent))
        .flex()
        .items_start()
        .child(
            div()
                .w(px(marker))
                .flex_none()
                .pr(px(6.))
                .text_right()
                .text_size(px(font_size))
                .line_height(px(font_size * spacing))
                .children(list.marker.clone()),
        )
        .child(div().flex_1().min_w_0().child(body))
        .into_any_element()
}

impl Reader {
    fn study_bar(&self, book: &Book, c: Colors, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors {
            ink: c.study_text,
            ..c
        };
        let saved = book.notebook.as_ref().map_or(0, |n| n.entries.len());
        let bookmark = book.notebook.as_ref().is_ok_and(|n| {
            n.entries.iter().any(|e| {
                e.kind == crate::Kind::Bookmark && e.place.position.index == book.displayed.index
            })
        });
        div()
            .id("study-bar")
            .bg(rgb(c.study_bar))
            .text_color(rgb(c.study_text))
            .flex()
            .flex_none()
            .h(px(39.))
            .items_center()
            .gap_1()
            .px_3()
            .border_b_1()
            .border_color(rgb(c.border))
            .text_size(c.ui_px(12.))
            .child(tool(
                c,
                "left",
                format!("Back   {}", self.settings.shortcut("back")),
                !book.back.is_empty(),
                false,
                cx.listener(|r, _, w, cx| r.history(true, w, cx)),
            ))
            .child(tool(
                c,
                "right",
                format!("Forward   {}", self.settings.shortcut("forward")),
                !book.forward.is_empty(),
                false,
                cx.listener(|r, _, w, cx| r.history(false, w, cx)),
            ))
            .child(
                div()
                    .ml_2()
                    .text_color(rgb(c.muted))
                    .truncate()
                    .min_w_0()
                    .flex_1()
                    .child(book.source.label(book.displayed.index)),
            )
            .when(book.source.is_pdf(), |el| {
                el.child(tool(
                    c,
                    "trim",
                    format!("Trim PDF margins   {}", self.settings.shortcut("trim")),
                    true,
                    book.trim,
                    cx.listener(|r, _, _, cx| r.toggle_trim(cx)),
                ))
            })
            .child(tool(
                c,
                "focus-mode",
                format!("Focus mode   {}", self.settings.shortcut("focus-mode")),
                true,
                false,
                cx.listener(|r, _, w, cx| r.toggle_focus(w, cx)),
            ))
            .child(button(
                c,
                "find",
                "Find",
                !book.loading,
                false,
                cx.listener(|r, _, w, cx| r.find(w, cx)),
            ))
            .child(button(
                c,
                "bookmark",
                if bookmark { "Bookmarked" } else { "Bookmark" },
                !book.loading,
                bookmark,
                cx.listener(|r, _, w, cx| r.annotate(crate::Kind::Bookmark, w, cx)),
            ))
            .child(button(
                c,
                "notebook",
                format!("Notebook  {saved}"),
                !book.loading,
                false,
                cx.listener(|r, _, w, cx| r.notebook(w, cx)),
            ))
            .child(button(
                c,
                "ask",
                "Ask ChatGPT",
                !book.loading,
                self.chat_open,
                cx.listener(|r, _, w, cx| r.ask_chat(w, cx)),
            ))
            .child(div().mx_1().w(px(1.)).h(px(16.)).bg(rgb(c.border)))
            .child(button(
                c,
                "split",
                if self.split.is_some() {
                    "Move back to tabs"
                } else if self.tabs.len() == 1 {
                    "Split view"
                } else {
                    "Split tab"
                },
                !self.opening,
                self.split.is_some(),
                cx.listener(|r, _, w, cx| r.toggle_split(w, cx)),
            ))
    }

    fn image_viewer(
        &self,
        pic: &Picture,
        zoom: u16,
        window: &Window,
        c: Colors,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let viewport = window.viewport_size();
        let width = (f32::from(viewport.width) - 40.)
            .min((f32::from(viewport.height) - 110.) * pic.width / pic.height)
            * f32::from(zoom)
            / 100.;
        div()
            .id("image-viewer")
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgb(c.canvas))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .h(px(54.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .px_4()
                    .gap_2()
                    .bg(rgb(c.panel))
                    .child(tool(
                        c,
                        "minus",
                        "Zoom out",
                        zoom > 50,
                        false,
                        cx.listener(|r, _, _, cx| r.change_zoom(r.zoom() - 25, cx)),
                    ))
                    .child(button(
                        c,
                        "fit",
                        format!("Fit · {zoom}%"),
                        true,
                        false,
                        cx.listener(|r, _, _, cx| r.change_zoom(100, cx)),
                    ))
                    .child(tool(
                        c,
                        "plus",
                        "Zoom in",
                        zoom < 500,
                        false,
                        cx.listener(|r, _, _, cx| r.change_zoom(r.zoom() + 25, cx)),
                    ))
                    .child(button(
                        c,
                        "done",
                        "Done",
                        true,
                        true,
                        cx.listener(|r, _, _, cx| {
                            r.diagram = None;
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .id("image-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_scroll()
                    .child(
                        div()
                            .w(px(width))
                            .min_w_full()
                            .min_h_full()
                            .flex()
                            .justify_center()
                            .items_center()
                            .child(picture_element(pic, width)),
                    ),
            )
    }
}
