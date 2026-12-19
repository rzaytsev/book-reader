use std::{
    collections::{HashSet, VecDeque},
    fs,
    ops::Range,
    path::PathBuf,
    sync::Arc,
};

use gpui::{
    App, AppContext, Bounds, ClipboardItem, Context, CursorStyle, ElementInputHandler,
    EntityInputHandler, FocusHandle, HighlightStyle, MouseButton, Pixels, Point, Render,
    ScrollStrategy, StyledText, TextLayout, UTF16Selection, UniformListScrollHandle, WeakEntity,
    Window, actions, canvas, div, fill, prelude::*, px, relative, rgb, rgba, size, uniform_list,
};
use nucleo_matcher::{
    Config, Matcher, Utf32Str,
    pattern::{CaseMatching, Normalization, Pattern},
};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    Reader,
    icons::icon,
    settings::{Colors, abbreviated},
};

actions!(
    library,
    [
        Choose,
        ReviewDue,
        Again,
        Remembered,
        Cancel,
        Up,
        Down,
        Backspace,
        ForwardDelete,
        Left,
        Right,
        SelectAll,
        Paste,
        Copy
    ]
);

pub struct BookFile {
    path: PathBuf,
    title: String,
    folder: String,
    search: String,
    format: &'static str,
}

impl BookFile {
    fn from_path(path: PathBuf) -> Option<Self> {
        let format = match path.extension()?.to_str()? {
            ext if ext.eq_ignore_ascii_case("epub") => "EPUB",
            ext if ext.eq_ignore_ascii_case("pdf") => "PDF",
            _ => return None,
        };
        let title = path.file_stem()?.to_string_lossy().into_owned();
        let folder = abbreviated(path.parent()?);
        let search = abbreviated(&path);
        Some(Self {
            path,
            title,
            folder,
            search,
            format,
        })
    }
}

fn index_files(directories: &[PathBuf]) -> Vec<BookFile> {
    let mut pending: VecDeque<_> = directories
        .iter()
        .filter_map(|path| path.canonicalize().ok())
        .collect();
    let mut visited = HashSet::new();
    let mut files = Vec::new();

    while let Some(directory) = pending.pop_front() {
        if !visited.insert(directory.clone()) {
            continue;
        }
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                pending.push_back(path);
            } else if (kind.is_file() || kind.is_symlink() && path.is_file())
                && let Some(file) = BookFile::from_path(path)
            {
                files.push(file);
            }
        }
    }
    files.sort_by_cached_key(|file| (file.title.to_lowercase(), file.search.to_lowercase()));
    files
}

fn ranked_files(files: &[BookFile], pattern: &Pattern, matcher: &mut Matcher) -> Vec<usize> {
    if pattern.atoms.is_empty() {
        return (0..files.len()).collect();
    }
    let mut buffer = Vec::new();
    let mut path_buffer = Vec::new();
    let mut ranked = Vec::new();
    for (index, file) in files.iter().enumerate() {
        let name = Utf32Str::new(&file.search[file.folder.len() + 1..], &mut buffer);
        let path = Utf32Str::new(&file.search, &mut path_buffer);
        let score = pattern.atoms.iter().try_fold(0u32, |total, atom| {
            // Prefer a match in the filename. Exclusions apply to the entire path.
            if !atom.negative
                && let Some(score) = atom.score(name, matcher)
            {
                return Some(total + u32::from(score) + 32);
            }
            atom.score(path, matcher)
                .map(|score| total + u32::from(score))
        });
        if let Some(score) = score {
            ranked.push((std::cmp::Reverse(score), index));
        }
    }
    ranked.sort_unstable();
    ranked.into_iter().map(|(_, index)| index).collect()
}

#[path = "chat.rs"]
mod chat;
#[path = "panel.rs"]
mod panel;
use panel::Mode;

pub struct Picker {
    mode: Mode,
    message: Option<String>,
    task: Option<gpui::Task<()>>,
    matcher: Matcher,
    pattern: Pattern,
    reader: WeakEntity<Reader>,
    focus: FocusHandle,
    pub(crate) colors: Colors,
    files: Arc<Vec<BookFile>>,
    matches: Arc<Vec<usize>>,
    active: usize,
    scroll: UniformListScrollHandle,
    scanning: bool,
    history: bool,
    query: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    layout: Option<TextLayout>,
}

impl Reader {
    pub fn show_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = cx.focus_handle();
        focus.focus(window);
        let mut picker = Picker::base(
            cx.weak_entity(),
            self.settings.colors(),
            focus,
            Mode::Library,
        );
        picker.history = true;
        picker.files = Arc::new(
            self.recent
                .iter()
                .cloned()
                .filter_map(BookFile::from_path)
                .collect(),
        );
        picker.filter();
        self.picker = Some(cx.new(|_| picker));
        cx.notify();
    }

    pub fn toggle_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.diagram = None;
        self.selection_menu = None;
        self.seeking = None;
        if self.picker.is_some() {
            self.close_picker(window, cx);
            return;
        }
        if self.opening || self.picking {
            return;
        }
        let reader = cx.weak_entity();
        let colors = self.settings.colors();
        let cached = self.library.clone();
        let directories = self.settings.directories.clone();
        self.picker =
            Some(cx.new(|cx| Picker::new(reader, colors, cached, directories, window, cx)));
        cx.notify();
    }

    pub fn close_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.picker = None;
        self.focus.focus(window);
        cx.notify();
    }
}

impl Picker {
    fn new(
        reader: WeakEntity<Reader>,
        colors: Colors,
        cached: Option<Arc<Vec<BookFile>>>,
        directories: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window);
        let directories_to_scan = directories.clone();
        let scan = cx.background_spawn(async move { Arc::new(index_files(&directories_to_scan)) });
        cx.spawn(async move |picker, cx| {
            let files = scan.await;
            picker
                .update(cx, |picker, cx| {
                    let active_path = picker
                        .matches
                        .get(picker.active)
                        .map(|&index| picker.files[index].path.clone());
                    picker.files = files.clone();
                    picker.scanning = false;
                    picker.filter();
                    if let Some(path) = active_path
                        && let Some(index) = picker
                            .matches
                            .iter()
                            .position(|&i| picker.files[i].path == path)
                    {
                        picker.active = index;
                        picker.scroll.scroll_to_item(index, ScrollStrategy::Center);
                    }
                    picker
                        .reader
                        .update(cx, |reader, _| {
                            if reader.settings.directories == directories {
                                reader.library = Some(files);
                            }
                        })
                        .ok();
                    cx.notify();
                })
                .ok();
        })
        .detach();
        let mut picker = Self::base(reader, colors, focus, Mode::Library);
        picker.files = cached.unwrap_or_default();
        picker.scanning = true;
        picker.filter();
        picker
    }

    fn base(reader: WeakEntity<Reader>, colors: Colors, focus: FocusHandle, mode: Mode) -> Self {
        Self {
            mode,
            message: None,
            task: None,
            matcher: Matcher::new(Config::DEFAULT.match_paths()),
            pattern: Pattern::default(),
            reader,
            focus,
            colors,
            files: Arc::default(),
            matches: Arc::default(),
            active: 0,
            scroll: UniformListScrollHandle::new(),
            scanning: false,
            history: false,
            query: String::new(),
            selected: 0..0,
            marked: None,
            layout: None,
        }
    }

    fn filter(&mut self) {
        self.pattern
            .reparse(&self.query, CaseMatching::Ignore, Normalization::Smart);
        self.matches = Arc::new(ranked_files(&self.files, &self.pattern, &mut self.matcher));
        self.active = 0;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    fn matched_title(&mut self, title: &str) -> StyledText {
        // Only calculate highlight ranges for the visible rows.
        let mut indices = Vec::new();
        let mut buffer = Vec::new();
        let name = Utf32Str::new(title, &mut buffer);
        for atom in &self.pattern.atoms {
            if !atom.negative {
                atom.indices(name, &mut self.matcher, &mut indices);
            }
        }
        indices.sort_unstable();
        indices.dedup();
        let mut matches = indices.into_iter().peekable();
        let style = HighlightStyle {
            font_weight: Some(gpui::FontWeight::BOLD),
            color: Some(rgb(self.colors.accent).into()),
            ..Default::default()
        };
        let highlights = title
            .grapheme_indices(true)
            .enumerate()
            .filter_map(|(i, (start, ch))| {
                matches
                    .next_if_eq(&(i as u32))
                    .map(|_| (start..start + ch.len(), style))
            });
        StyledText::new(title.to_owned()).with_highlights(highlights)
    }

    fn move_by(&mut self, delta: isize, cx: &mut Context<Self>) {
        if !self.matches.is_empty() {
            self.active = self
                .active
                .saturating_add_signed(delta)
                .min(self.matches.len() - 1);
            self.scroll
                .scroll_to_item(self.active, ScrollStrategy::Center);
            cx.notify();
        }
    }

    fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.mode, Mode::Chat(_)) {
            self.send_question(cx);
            return;
        }
        if !matches!(self.mode, Mode::Library) {
            self.accept_panel(index, window, cx);
            return;
        }
        if let Some(&file) = self.matches.get(index) {
            let path = self.files[file].path.clone();
            self.reader
                .update(cx, |reader, cx| {
                    reader.close_picker(window, cx);
                    reader.open(path, window, cx);
                })
                .ok();
        }
    }

    fn cancel(&self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.mode, Mode::Chat(_)) {
            self.dismiss_chat(window, cx);
            return;
        }
        self.reader
            .update(cx, |reader, cx| reader.close_picker(window, cx))
            .ok();
    }

    fn boundary(&self, start: usize, forward: bool) -> usize {
        if forward {
            start
                + self.query[start..]
                    .graphemes(true)
                    .next()
                    .map_or(0, str::len)
        } else {
            self.query[..start]
                .grapheme_indices(true)
                .next_back()
                .map_or(0, |(start, _)| start)
        }
    }

    fn delete(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            let boundary = self.boundary(self.selected.start, forward);
            self.selected = self.selected.start.min(boundary)..self.selected.start.max(boundary);
        }
        self.replace(None, "", cx);
    }

    fn move_caret(&mut self, forward: bool, cx: &mut Context<Self>) {
        let offset = if self.selected.is_empty() {
            self.boundary(self.selected.start, forward)
        } else if forward {
            self.selected.end
        } else {
            self.selected.start
        };
        self.selected = offset..offset;
        cx.notify();
    }

    fn replace(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Range<usize> {
        let range = range
            .map(|range| self.byte_range(range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selected.clone());
        let text = text.replace(['\n', '\r', '\t'], " ");
        self.query.replace_range(range.clone(), &text);
        let end = range.start + text.len();
        self.selected = end..end;
        self.marked = None;
        if matches!(self.mode, Mode::Library) {
            self.filter();
        } else if !matches!(self.mode, Mode::Chat(_)) {
            self.filter_panel(cx);
        }
        cx.notify();
        range.start..end
    }

    fn byte_range(&self, range: Range<usize>) -> Range<usize> {
        byte_index(&self.query, range.start)..byte_index(&self.query, range.end)
    }

    fn utf16_range(&self, range: Range<usize>) -> Range<usize> {
        self.query[..range.start].encode_utf16().count()
            ..self.query[..range.end].encode_utf16().count()
    }

    fn input(&mut self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let colors = self.colors;
        let selection = self.selected.clone();
        let placeholder = self.query.is_empty();
        let styled = StyledText::new(if placeholder {
            if self.history {
                "Search reading history…"
            } else {
                self.mode.placeholder()
            }
            .into()
        } else {
            self.query.clone()
        })
        .with_highlights((!selection.is_empty()).then_some((
            selection.clone(),
            HighlightStyle {
                background_color: Some(rgb(colors.selection).into()),
                ..Default::default()
            },
        )));
        let layout = styled.layout().clone();
        self.layout = Some(layout.clone());
        let entity = cx.entity();
        let focus = self.focus.clone();

        div()
            .id("search")
            .relative()
            .min_h(px(53.))
            .py_2()
            .max_h(px(152.))
            .overflow_hidden()
            .flex_none()
            .flex()
            .items_center()
            .px_4()
            .border_b_1()
            .border_color(rgb(colors.border))
            .text_size(colors.ui_px(if matches!(self.mode, Mode::Chat(_)) {
                14.
            } else {
                17.
            }))
            .text_color(rgb(if placeholder {
                colors.muted
            } else if matches!(self.mode, Mode::Chat(_)) {
                colors.chat_text
            } else {
                colors.dialog_text
            }))
            .cursor(CursorStyle::IBeam)
            .gap_3()
            .child(icon(
                if matches!(self.mode, Mode::Compose(_) | Mode::Chat(_)) {
                    "file"
                } else {
                    "search"
                },
                19.,
                colors.muted,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when(
                        !matches!(self.mode, Mode::Compose(_) | Mode::Chat(_)),
                        |el| el.truncate(),
                    )
                    .child(styled),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, cx| {
                        if focus.is_focused(window) {
                            window.handle_input(
                                &focus,
                                ElementInputHandler::new(bounds, entity),
                                cx,
                            );
                            if selection.is_empty()
                                && let Some(origin) = layout.position_for_index(selection.start)
                                && origin.x < bounds.right() - px(16.)
                            {
                                window.paint_quad(fill(
                                    Bounds::new(origin, size(px(1.5), layout.line_height())),
                                    rgb(colors.accent),
                                ));
                            }
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|picker, event: &gpui::MouseDownEvent, window, cx| {
                    picker.focus.focus(window);
                    if let Some(layout) = &picker.layout {
                        let ix = layout
                            .index_for_position(event.position)
                            .unwrap_or_else(|ix| ix);
                        let ix = picker.query.floor_char_boundary(ix.min(picker.query.len()));
                        picker.selected = ix..ix;
                        cx.notify();
                    }
                }),
            )
    }
}

fn byte_index(text: &str, index: usize) -> usize {
    let mut units = 0;
    for (byte, ch) in text.char_indices() {
        units += ch.len_utf16();
        if units > index {
            return byte;
        }
    }
    text.len()
}

impl EntityInputHandler for Picker {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let bytes = self.byte_range(range.clone());
        let proper = self.utf16_range(bytes.clone());
        if proper != range {
            *adjusted = Some(proper);
        }
        Some(self.query[bytes].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.utf16_range(self.selected.clone()),
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.clone().map(|range| self.utf16_range(range))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace(range, text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let marked = self.replace(range, text, cx);
        if !marked.is_empty() {
            if let Some(range) = selected {
                let added = &self.query[marked.clone()];
                self.selected = marked.start + byte_index(added, range.start)
                    ..marked.start + byte_index(added, range.end);
            }
            self.marked = Some(marked);
        }
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let ix = byte_index(&self.query, range.start);
        let origin = layout.position_for_index(ix)?;
        Some(Bounds::new(origin, size(px(1.), bounds.size.height)))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let ix = self.layout.as_ref()?.index_for_position(point).ok()?;
        Some(
            self.query[..self.query.floor_char_boundary(ix.min(self.query.len()))]
                .encode_utf16()
                .count(),
        )
    }
}

impl Picker {
    fn shortcut(&self, id: &str, cx: &App) -> String {
        self.reader
            .upgrade()
            .map(|r| r.read(cx).settings.shortcut(id))
            .unwrap_or_default()
    }

    fn controls(&self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        div()
            .id("library-backdrop")
            .key_context(if matches!(self.mode, Mode::Review { .. }) {
                "LibraryPicker CardReview"
            } else {
                "LibraryPicker"
            })
            .track_focus(&self.focus)
            .on_action(cx.listener(|picker, _: &Cancel, window, cx| picker.cancel(window, cx)))
            .on_action(cx.listener(|p, _: &Again, _, cx| p.grade(false, cx)))
            .on_action(cx.listener(|p, _: &Remembered, _, cx| p.grade(true, cx)))
            .on_action(cx.listener(|picker, _: &ReviewDue, _, cx| picker.start_review(cx)))
            .on_action(cx.listener(|picker, _: &Choose, window, cx| {
                picker.choose(picker.active, window, cx)
            }))
            .on_action(cx.listener(|picker, _: &Up, _, cx| picker.move_by(-1, cx)))
            .on_action(cx.listener(|picker, _: &Down, _, cx| picker.move_by(1, cx)))
            .on_action(cx.listener(|picker, _: &Backspace, _, cx| picker.delete(false, cx)))
            .on_action(cx.listener(|picker, _: &ForwardDelete, _, cx| picker.delete(true, cx)))
            .on_action(cx.listener(|picker, _: &Left, _, cx| picker.move_caret(false, cx)))
            .on_action(cx.listener(|picker, _: &Right, _, cx| picker.move_caret(true, cx)))
            .on_action(cx.listener(|picker, _: &SelectAll, _, cx| {
                picker.selected = 0..picker.query.len();
                cx.notify();
            }))
            .on_action(cx.listener(|picker, _: &Paste, _, cx| {
                if !picker.chat_pending()
                    && let Some(text) = cx.read_from_clipboard().and_then(|clip| clip.text())
                {
                    picker.replace(None, &text, cx);
                }
            }))
            .on_action(cx.listener(|picker, _: &Copy, _, cx| {
                if !picker.selected.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        picker.query[picker.selected.clone()].to_owned(),
                    ));
                }
            }))
    }

    fn backdrop(&self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        self.controls(cx)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|picker, _, window, cx| picker.cancel(window, cx)),
            )
            .absolute()
            .inset_0()
            .bg(rgba((self.colors.backdrop << 8) | 0x5c))
            .flex()
            .justify_center()
            .items_start()
            .pt(px(46.))
    }
}

impl Render for Picker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.colors;
        if matches!(self.mode, Mode::Chat(_)) {
            return self.render_chat(cx);
        }
        let backdrop = self.backdrop(cx);
        if !matches!(self.mode, Mode::Library) {
            return backdrop.child(self.panel(cx)).into_any_element();
        }
        let input = self.input(cx);
        let result_text = match (self.scanning, self.matches.len(), self.query.is_empty()) {
            (true, _, _) => "Searching folders…".to_owned(),
            (false, 0, true) if self.history => "No reading history yet.".to_owned(),
            (false, 0, true) => "No EPUB or PDF files found. Add folders in Settings.".to_owned(),
            (false, 0, false) => "No matching files.".to_owned(),
            (false, 1, _) => "1 file".to_owned(),
            (false, count, _) => format!("{count} files"),
        };
        let files = self.files.clone();
        let matches = self.matches.clone();
        let selected = self.active;
        backdrop
            .child(
                div()
                    .id("library-picker")
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .w(px(640.))
                    .max_w(relative(0.93))
                    .h(px(92. + 54. * matches.len().min(7) as f32))
                    .max_h(relative(0.87))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .rounded_xl()
                    .shadow_lg()
                    .border_1()
                    .border_color(rgb(colors.border))
                    .bg(rgb(colors.dialog))
                    .text_color(rgb(colors.dialog_text))
                    .child(input)
                    .child(
                        uniform_list(
                            "results",
                            matches.len(),
                            cx.processor(move |picker, range: Range<usize>, _, cx| {
                                range
                                    .map(|index| {
                                        let file = &files[matches[index]];
                                        div().h(px(54.)).px_2().py_1().child(
                                            div()
                                                .id(index)
                                                .h_full()
                                                .px_2()
                                                .gap_3()
                                                .flex()
                                                .items_center()
                                                .rounded_md()
                                                .cursor_pointer()
                                                .when(index == selected, |row| {
                                                    row.bg(rgb(colors.active))
                                                })
                                                .hover(move |style| style.bg(rgb(colors.hover)))
                                                .on_click(cx.listener(
                                                    move |picker, _, window, cx| {
                                                        picker.choose(index, window, cx)
                                                    },
                                                ))
                                                .child(icon(
                                                    if file.format == "EPUB" {
                                                        "book"
                                                    } else {
                                                        "file"
                                                    },
                                                    19.,
                                                    colors.accent,
                                                ))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .flex()
                                                        .flex_col()
                                                        .child(
                                                            div()
                                                                .truncate()
                                                                .font_weight(
                                                                    gpui::FontWeight::MEDIUM,
                                                                )
                                                                .child(
                                                                    picker
                                                                        .matched_title(&file.title),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .truncate()
                                                                .text_size(colors.ui_px(11.))
                                                                .text_color(rgb(colors.muted))
                                                                .child(file.folder.clone()),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .text_size(colors.ui_px(11.))
                                                        .text_color(rgb(colors.muted))
                                                        .child(file.format),
                                                ),
                                        )
                                    })
                                    .collect()
                            }),
                        )
                        .track_scroll(self.scroll.clone())
                        .flex_1()
                        .min_h_0(),
                    )
                    .child(
                        div()
                            .h(px(37.))
                            .flex_none()
                            .px_4()
                            .gap_3()
                            .flex()
                            .items_center()
                            .justify_between()
                            .border_t_1()
                            .border_color(rgb(colors.border))
                            .text_color(rgb(colors.muted))
                            .text_size(colors.ui_px(11.))
                            .rounded_b_xl()
                            .bg(rgb(colors.panel))
                            .child(result_text)
                            .child(format!(
                                "{} {} Select    {} Open    {} Close",
                                self.shortcut("prev-result", cx),
                                self.shortcut("next-result", cx),
                                self.shortcut("confirm", cx),
                                self.shortcut("cancel", cx)
                            )),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_picker_ranks_names_and_filters_paths_and_formats() {
        let files = [
            ("Books", "Field Guide", "PDF"),
            ("Books/Field Guide", "Notes", "EPUB"),
            ("Books", "Fldgd", "PDF"),
            ("Books", "Árbol", "EPUB"),
        ]
        .map(|(folder, title, format)| {
            let search = format!("{folder}/{title}.{format}");
            BookFile {
                path: PathBuf::from(&search),
                title: title.into(),
                folder: folder.into(),
                search,
                format,
            }
        });
        let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
        let mut search = |query| {
            let pattern = Pattern::parse(query, CaseMatching::Ignore, Normalization::Smart);
            ranked_files(&files, &pattern, &mut matcher)
                .into_iter()
                .map(|index| files[index].title.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(search("FLDGD"), ["Fldgd", "Field Guide", "Notes"]);
        assert_eq!(search("pdf fldgd !guide"), ["Fldgd"]);
        assert_eq!(search("fldgd nts epub"), ["Notes"]);
        assert_eq!(search("arbl"), ["Árbol"]);
        assert!(search("zzzzzzzz").is_empty());
        assert_eq!(search("").len(), files.len());
    }
}
