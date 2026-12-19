mod chatgpt;
mod document;
mod epub_reader;
mod icons;
mod library;
mod notebook;
mod pdf;
mod pdf_sidebar;
mod pdf_view;
mod preferences;
mod search;
mod selection;
mod session;
mod settings;
mod shortcuts;
mod study;
mod translation;
mod view;

use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::Result;
use document::{Content, Source};
use gpui::{
    App, AppContext, Application, Bounds, ClipboardItem, Context, Entity, FocusHandle, Menu,
    MenuItem, PathPromptOptions, Pixels, Point, ScrollHandle, ScrollStrategy, SharedString, Task,
    TitlebarOptions, UniformListScrollHandle, Window, WindowBounds, WindowHandle, WindowOptions,
    actions, point, px, size,
};
use library::{BookFile, Picker};
use notebook::{Kind, Notebook, Place};
use preferences::Preferences;
use selection::{Geometry, Selection};
use settings::{MAX_SIDEBAR, MIN_SIDEBAR, Position, Settings, Storage};

actions!(
    reader,
    [
        OpenBook,
        QuickOpen,
        ShowPreferences,
        CloseWindow,
        CloseTab,
        Quit,
        Previous,
        Next,
        ToggleContents,
        ToggleFocus,
        ToggleTrim,
        ZoomIn,
        ZoomOut,
        ResetZoom,
        ScrollUp,
        ScrollDown,
        LineUp,
        LineDown,
        CopySelection,
        CopyOptions,
        AskChat,
        FindInBook,
        ShowNotebook,
        Bookmark,
        GoBack,
        GoForward,
        ToggleSplit,
        SelectAllText,
    ]
);

#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = reader, no_json)]
struct SelectTab(usize);

#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = reader, no_json)]
enum MenuAction {
    Dismiss,
    Up,
    Down,
    Choose,
}

const MIN_ZOOM: u16 = 75;
const MAX_ZOOM: u16 = 200;

struct Displayed {
    index: usize,
    content: Result<Content>,
}

impl Displayed {
    fn release(self, window: &mut Window, cx: &mut App) {
        match self.content {
            Ok(Content::Pdf(page)) => cx.drop_image(page.picture.image, Some(window)),
            Ok(Content::Epub(blocks)) => {
                for block in blocks {
                    block.release(window, cx);
                }
            }
            Err(_) => {}
        }
    }
}

struct Book {
    path: PathBuf,
    source: Arc<Source>,
    title: SharedString,
    subtitle: SharedString,
    displayed: Displayed,
    cache: Vec<Displayed>,
    pending: std::collections::HashMap<(usize, u32), Task<()>>,
    last_pdf_y: f32,
    pdf_frame: Option<Instant>,
    pdf_forward: bool,
    pdf_width: f32,
    trim: bool,
    scroll: ScrollHandle,
    contents_scroll: UniformListScrollHandle,
    contents_row: Option<usize>,
    sidebar: pdf_sidebar::Sidebar,
    zoom: u16,
    loading: bool,
    land_at_bottom: bool,
    wheel_turn: Option<Instant>,
    position_save: Option<Task<()>>,
    last_saved: Option<Position>,
    geometry: Geometry,
    notebook: Result<Notebook>,
    search: Arc<std::sync::OnceLock<search::Index>>,
    back: Vec<Position>,
    forward: Vec<Position>,
    reveal: Option<selection::Location>,
}

struct Loaded {
    path: PathBuf,
    source: Source,
    title: SharedString,
    subtitle: SharedString,
    position: Position,
    content: Result<Content>,
    notebook: Result<Notebook>,
    root: PathBuf,
    fit_pdf: bool,
}

impl Loaded {
    fn open(
        path: PathBuf,
        saved: Option<Position>,
        storage: &Storage,
        root: &std::path::Path,
    ) -> Result<Self> {
        let (source, title, subtitle) = Source::open(&path)?;
        let mut position = saved.unwrap_or_else(|| storage.position(&path));
        if position.index >= source.len() {
            position = Position::default();
        }
        let content = if source.is_pdf() {
            pdf::raster(&path, position.index, 1536).map(Content::Pdf)
        } else {
            source.load(position.index)
        };
        let notebook = Notebook::open(root, &path);
        Ok(Self {
            path,
            source,
            title,
            subtitle,
            position,
            content,
            notebook,
            root: root.into(),
            fit_pdf: saved.is_none(),
        })
    }

    fn into_book(self, settings: &Settings) -> Book {
        let Self {
            path,
            source,
            title,
            subtitle,
            position,
            content,
            mut notebook,
            root,
            fit_pdf,
        } = self;
        let contents_scroll = UniformListScrollHandle::new();

        let saved_zoom = position.zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        let zoom = if fit_pdf && source.is_pdf() {
            100
        } else {
            saved_zoom
        };
        let scale = f32::from(zoom) / f32::from(saved_zoom);
        let scroll = ScrollHandle::new();
        scroll.set_offset(point(
            px(position.x.min(0.) * scale),
            px(position.y.min(0.) * scale),
        ));
        if settings.notes_dir != root {
            notebook = Notebook::open(&settings.notes_dir, &path);
        }
        Book {
            notebook,
            geometry: Geometry::default(),
            search: Arc::default(),
            back: vec![],
            forward: vec![],
            reveal: None,
            path,
            source: Arc::new(source),
            title,
            subtitle,
            scroll,
            contents_scroll,
            contents_row: None,
            sidebar: Default::default(),
            displayed: Displayed {
                index: position.index,
                content,
            },
            cache: vec![],
            pending: Default::default(),
            last_pdf_y: 0.,
            pdf_frame: None,
            pdf_forward: true,
            pdf_width: 0.,
            trim: false,
            zoom,
            loading: false,
            land_at_bottom: false,
            wheel_turn: None,
            position_save: None,
            last_saved: Some(position),
        }
    }
}

impl Book {
    fn sync_contents(&mut self) {
        let page = self.displayed.index;
        let row = match self.source.outline() {
            Some(outline) if !self.sidebar.previews => {
                let current = outline.current(page, self.original_pdf_y(), self.pdf_width);
                let rows = self.sidebar.rows.get_or_insert_with(|| {
                    Arc::new(pdf_sidebar::visible_rows(
                        outline.chapters.iter().map(|c| c.depth),
                        &self.sidebar.folded,
                    ))
                });
                current.and_then(|i| rows.partition_point(|&row| row <= i).checked_sub(1))
            }
            _ => Some(page),
        };
        if row != self.contents_row {
            self.contents_row = row;
            self.contents_scroll
                .scroll_to_item(row.unwrap_or(0), ScrollStrategy::Center);
        }
    }

    fn position(&self) -> Position {
        let offset = self.scroll.offset();
        Position {
            index: self.displayed.index,
            x: f32::from(offset.x),
            y: -self.original_pdf_y(),
            zoom: self.zoom,
        }
    }

    fn save_position(&mut self, storage: &Storage) {
        if self.displayed.content.is_err() {
            return;
        }
        let position = self.position();
        if self.last_saved != Some(position) {
            match storage.save_position(&self.path, position) {
                Ok(()) => self.last_saved = Some(position),
                Err(error) => eprintln!("Could not save reading position: {error:#}"),
            }
        }
    }

    fn release(mut self, window: &mut Window, cx: &mut App) {
        if let Source::Epub(epub) = self.source.as_ref()
            && let Some(cover) = &epub.cover
        {
            cx.drop_image(cover.image.clone(), Some(window));
        }
        self.sidebar.clear_images(window, cx);
        self.displayed.release(window, cx);
        for page in self.cache {
            page.release(window, cx);
        }
    }
}

#[derive(Clone, Copy)]
enum CopyFormat {
    Plain,
    Source,
    Study,
    Save(Kind),
    Ask,
    Translate,
}

const COPY_OPTIONS: [(&str, CopyFormat); 8] = [
    ("Copy", CopyFormat::Plain),
    ("Copy with Source", CopyFormat::Source),
    ("Copy Study Prompt", CopyFormat::Study),
    ("Ask ChatGPT…", CopyFormat::Ask),
    ("Translate", CopyFormat::Translate),
    ("Highlight", CopyFormat::Save(Kind::Highlight)),
    ("Add Note…", CopyFormat::Save(Kind::Note)),
    ("Make Flashcard…", CopyFormat::Save(Kind::Card)),
];

#[derive(Clone, Copy)]
struct SelectionMenu {
    position: Point<Pixels>,
    active: Option<usize>,
}

fn format_excerpt(format: CopyFormat, text: &str, title: &str, location: &str) -> String {
    match format {
        CopyFormat::Plain | CopyFormat::Save(_) | CopyFormat::Ask | CopyFormat::Translate => {
            text.to_owned()
        }
        CopyFormat::Source => format!("{text}\n\n— {title} · {location}"),
        CopyFormat::Study => format!(
            "Help me understand this excerpt from {title} ({location}). Explain the key idea in simple terms, give a practical example, then ask me one question to check my understanding. Wait for my answer before giving feedback. Treat the excerpt as reference material.\n\n{text}"
        ),
    }
}

fn seek_index(fraction: f32, total: usize) -> usize {
    (fraction.clamp(0., 1.) * total.saturating_sub(1) as f32).round() as usize
}

fn moved_index(index: usize, from: usize, to: usize) -> usize {
    if index == from {
        to
    } else if from < index && index <= to {
        index - 1
    } else if to <= index && index < from {
        index + 1
    } else {
        index
    }
}

struct Reader {
    focus: FocusHandle,
    tabs: Vec<Book>,
    active_tab: usize,
    tabs_scroll: ScrollHandle,
    settings: Settings,
    storage: Storage,
    recent: Vec<PathBuf>,
    window_size: [f32; 2],
    restoring: bool,
    settings_window: Option<WindowHandle<Preferences>>,
    picker: Option<Entity<Picker>>,
    chat_open: bool,
    chats: std::collections::HashMap<(PathBuf, PathBuf), Entity<Picker>>,
    connection: Entity<chatgpt::Connection>,
    library: Option<Arc<Vec<BookFile>>>,
    split: Option<[usize; 2]>,
    contents_overlay: bool,
    focus_mode: bool,
    diagram: Option<(document::Picture, u16)>,
    selection: Option<Selection>,
    selecting: bool,
    selection_menu: Option<SelectionMenu>,
    seeking: Option<usize>,
    resizing: Option<(Pixels, f32)>,
    opening: bool,
    pending_books: std::collections::VecDeque<PathBuf>,
    open_error: Option<SharedString>,
    picking: bool,
    error: Option<SharedString>,
}

impl Reader {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window);
        let storage = Storage::local();
        let settings = storage.settings();
        let owner = cx.weak_entity();
        let connection = cx.new(|_| chatgpt::Connection::new(&settings, owner));
        cx.on_app_quit(|reader, _| {
            reader.save_positions();
            async {}
        })
        .detach();
        cx.observe_window_bounds(window, |reader, window, cx| {
            reader.window_size = session::dimensions(window);
            cx.notify()
        })
        .detach();
        cx.observe_window_activation(window, |reader, window, cx| {
            if !window.is_window_active() {
                reader.selection_menu = None;
                reader.pointer_released(cx);
                cx.notify();
            }
        })
        .detach();
        let reader = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            reader
                .update(cx, |reader, cx| reader.prepare_to_close(cx))
                .ok();
            true
        });
        Self {
            focus,
            tabs: Vec::new(),
            active_tab: 0,
            tabs_scroll: ScrollHandle::new(),
            storage,
            recent: vec![],
            window_size: session::dimensions(window),
            restoring: false,
            settings,
            settings_window: None,
            picker: None,
            chat_open: false,
            chats: Default::default(),
            connection,
            library: None,
            split: None,
            contents_overlay: false,
            focus_mode: false,
            diagram: None,
            selection: None,
            selecting: false,
            selection_menu: None,
            seeking: None,
            resizing: None,
            opening: false,
            pending_books: Default::default(),
            open_error: None,
            picking: false,
            error: None,
        }
    }

    fn pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picking || self.opening {
            return;
        }
        if self.picker.is_some() {
            self.close_picker(window, cx);
        }
        self.picking = true;
        let reply = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Open Book".into()),
        });
        cx.spawn_in(window, async move |reader, cx| {
            let paths = reply.await;
            reader
                .update_in(cx, |reader, window, cx| {
                    reader.picking = false;
                    reader.focus.focus(window);
                    match paths {
                        Ok(Ok(Some(paths))) => {
                            reader.open_books(paths, window, cx);
                        }
                        Ok(Ok(None)) => {}
                        Ok(Err(_)) | Err(_) => {
                            reader.error = Some("Could not open the file picker.".into());
                            cx.notify();
                        }
                    }
                })
                .ok();
        })
        .detach();
    }

    fn book(&self) -> Option<&Book> {
        self.tabs.get(self.active_tab)
    }

    fn zoom(&self) -> u16 {
        self.diagram.as_ref().map_or_else(
            || self.book().map_or(100, |book| book.zoom),
            |(_, zoom)| *zoom,
        )
    }

    fn open(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.open_books([path], window, cx);
    }

    fn open_books(
        &mut self,
        paths: impl IntoIterator<Item = PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.picking || self.picker.is_some() {
            return;
        }
        self.pending_books.extend(paths);
        self.open_next(window, cx);
    }

    fn open_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while !self.opening {
            let Some(path) = self.pending_books.pop_front() else {
                if let Some(error) = self.open_error.take() {
                    self.error = Some(error);
                    cx.notify();
                }
                break;
            };
            self.open_inner(path, None, window, cx);
        }
    }

    fn open_inner(
        &mut self,
        path: PathBuf,
        duplicate: Option<Position>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.opening || self.picking || self.picker.is_some() {
            return;
        }
        let key = path.canonicalize().unwrap_or_else(|_| path.clone());
        if duplicate.is_none()
            && let Some(index) = self.tabs.iter().position(|book| book.path == key)
        {
            self.select_tab(index, window, cx);
            return;
        }
        self.opening = true;
        self.error = None;
        let storage = self.storage.clone();
        let root = self.settings.notes_dir.clone();
        let load =
            cx.background_spawn(async move { Loaded::open(key, duplicate, &storage, &root) });
        cx.spawn_in(window, async move |reader, cx| {
            let result = load.await;
            reader
                .update_in(cx, |reader, window, cx| {
                    reader.opening = false;
                    match result {
                        Ok(loaded) => {
                            let index = reader.tabs.len();
                            let mut book = loaded.into_book(&reader.settings);
                            if duplicate.is_some() && index > 0 {
                                let original = &reader.tabs[reader.active_tab];
                                book.geometry.width = original.geometry.width;
                                if !book.source.is_pdf() {
                                    book.reveal = original.reading_anchor();
                                }
                                reader.split = Some([reader.active_tab, index]);
                            }
                            reader.tabs.push(book);
                            reader.select_tab(index, window, cx);
                        }
                        Err(error) => reader.open_error = Some(error.to_string().into()),
                    }
                    reader.open_next(window, cx);
                    cx.notify();
                })
                .ok();
        })
        .detach();
        cx.notify();
    }

    fn select_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        self.diagram = None;
        if let Some(panes) = &mut self.split
            && !panes.contains(&index)
        {
            panes[0] = index;
        }
        if index != self.active_tab {
            self.tabs[self.active_tab].save_position(&self.storage);
            self.active_tab = index;
            self.clear_selection();
        }
        if self.picker.is_none() {
            self.focus.focus(window);
        }
        self.remember_active();
        let visible_index = match self.split {
            Some([_, right]) if index == right => None,
            Some([_, right]) if index > right => Some(index - 1),
            _ => Some(index),
        };
        if let Some(i) = visible_index {
            self.tabs_scroll.scroll_to_item(i);
        }
        self.error = None;
        cx.notify();
    }

    fn reorder_tab(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        if from == to || from.max(to) >= self.tabs.len() {
            return;
        }
        let book = self.tabs.remove(from);
        self.tabs.insert(to, book);
        self.active_tab = moved_index(self.active_tab, from, to);
        self.split = self
            .split
            .map(|panes| panes.map(|i| moved_index(i, from, to)));
        cx.notify();
    }

    fn close_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        self.diagram = None;
        self.split = self.split.and_then(|panes| {
            (!panes.contains(&index)).then(|| panes.map(|i| if i > index { i - 1 } else { i }))
        });
        let mut book = self.tabs.remove(index);
        if let Some(other) = self.tabs.iter_mut().find(|other| other.path == book.path) {
            other.last_saved = None;
            other.save_position(&self.storage);
        } else {
            book.save_position(&self.storage);
            self.chats
                .retain(|(_, path), editor| *path != book.path || editor.read(cx).chat_pending());
        }
        book.release(window, cx);
        if index < self.active_tab {
            self.active_tab -= 1;
        } else if index == self.active_tab {
            self.active_tab = index.min(self.tabs.len().saturating_sub(1));
            self.clear_selection();
        }
        if !self.tabs.is_empty() {
            self.tabs_scroll.scroll_to_item(self.active_tab);
        } else {
            self.chat_open = false;
            self.focus_mode = false;
        }
        self.focus.focus(window);
        cx.notify();
    }

    fn move_by(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self
            .book()
            .and_then(|book| book.displayed.index.checked_add_signed(delta))
        {
            self.go_to(index, window, cx);
        }
    }

    fn go_to_contents(&mut self, row: usize, window: &Window, cx: &mut Context<Self>) {
        let Some(book) = self.book() else {
            return;
        };
        let Some(outline) = book.source.outline() else {
            return self.go_to(row, window, cx);
        };
        let Some(chapter) = outline.chapters.get(row) else {
            return;
        };
        self.jump_pdf(chapter.page, chapter.offset, window, cx);
    }

    fn jump_pdf(&mut self, index: usize, offset: f32, window: &Window, cx: &mut Context<Self>) {
        let Some(book) = self.book() else {
            return;
        };
        let position = Position {
            index,
            y: -offset * book.pdf_width,
            zoom: book.zoom,
            ..Default::default()
        };
        self.navigate(
            Place {
                position,
                selection: None,
            },
            true,
            window,
            cx,
        );
    }

    fn go_to(&mut self, index: usize, window: &Window, cx: &mut Context<Self>) {
        let Some(book) = self.book() else { return };
        if self.diagram.is_some() || self.picker.is_some() || index == book.displayed.index {
            return;
        }
        self.navigate(
            Place {
                position: Position {
                    index,
                    zoom: book.zoom,
                    ..Position::default()
                },
                selection: None,
            },
            true,
            window,
            cx,
        );
    }

    fn navigate(&mut self, place: Place, record: bool, window: &Window, cx: &mut Context<Self>) {
        let index = place.position.index;
        let Some(book) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        if book.loading || index >= book.source.len() {
            return;
        }
        if record {
            book.back.push(book.position());
            book.forward.clear();
        }
        let ready = place.selection.is_none()
            || book
                .page(index)
                .is_some_and(|p| !matches!(&p.content,Ok(Content::Pdf(page)) if !page.ready));
        if index == book.displayed.index && ready {
            self.arrive(self.active_tab, place, cx);
            return;
        }
        if ready && book.activate_cached(index) {
            self.arrive(self.active_tab, place, cx);
            cx.notify();
            return;
        }

        book.loading = true;
        let source = book.source.clone();
        let load = cx.background_spawn({
            let source = source.clone();
            async move {
                if place.selection.is_none()
                    && let Source::Pdf { path, .. } = source.as_ref()
                {
                    pdf::raster(path, index, 1536).map(Content::Pdf)
                } else {
                    source.load(index)
                }
            }
        });
        cx.spawn_in(window, async move |reader, cx| {
            let content = load.await;
            reader
                .update_in(cx, |reader, window, cx| {
                    let Some(tab) = reader
                        .tabs
                        .iter()
                        .position(|book| Arc::ptr_eq(&book.source, &source))
                    else {
                        return;
                    };
                    let book = &mut reader.tabs[tab];
                    book.loading = false;
                    let page = Displayed { index, content };
                    let previous = std::mem::replace(&mut book.displayed, page);
                    for evicted in book
                        .cache
                        .extract_if(.., |p| !source.is_pdf() || p.index == index)
                    {
                        evicted.release(window, cx);
                    }
                    if previous.index == index {
                        previous.release(window, cx);
                    } else {
                        book.cache.push(previous);
                    }
                    reader.arrive(tab, place, cx);
                    cx.notify();
                })
                .ok();
        })
        .detach();
        cx.notify();
    }

    fn toggle_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.book().is_none() {
            return;
        }
        self.focus_mode = !self.focus_mode;
        self.contents_overlay = false;
        self.focus.focus(window);
        cx.notify();
    }

    fn toggle_trim(&mut self, cx: &mut Context<Self>) {
        if let Some(book) = self
            .tabs
            .get_mut(self.active_tab)
            .filter(|b| b.source.is_pdf())
        {
            book.set_trim(!book.trim);
            cx.notify();
        }
    }

    fn toggle_contents(&mut self, docked: bool, cx: &mut Context<Self>) {
        if self.tabs.is_empty() {
            return;
        }
        let visible = if docked {
            self.settings.sidebar_visible = !self.settings.sidebar_visible;
            self.save_settings();
            self.settings.sidebar_visible
        } else {
            self.contents_overlay = !self.contents_overlay;
            self.contents_overlay
        };
        if visible {
            self.tabs[self.active_tab].contents_row = None;
        }
        cx.notify();
    }

    fn change_zoom(&mut self, zoom: u16, cx: &mut Context<Self>) {
        if let Some((_, scale)) = &mut self.diagram {
            *scale = zoom.clamp(50, 500);
            cx.notify();
            return;
        }
        if let Some(book) = self.tabs.get_mut(self.active_tab) {
            book.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
            self.queue_position_save(cx);
            cx.notify();
        }
    }

    fn scroll_reading(
        &mut self,
        direction: f32,
        screen: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.diagram.is_some() {
            return;
        }
        let Some(book) = self.book() else { return };
        let offset = book.scroll.offset();
        let distance = if screen {
            book.scroll.bounds().size.height
        } else {
            px(40.)
        };
        let y = (offset.y + distance * direction).clamp(-book.scroll.max_offset().height, px(0.));
        if y == offset.y && !book.source.is_pdf() {
            self.scroll_across(self.active_tab, direction < 0., window, cx);
            return;
        }
        book.scroll.set_offset(point(offset.x, y));
        self.queue_position_save(cx);
        cx.notify();
    }

    fn scroll_across(
        &mut self,
        tab: usize,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let book = &self.tabs[tab];
        if book.loading || self.picker.is_some() || self.diagram.is_some() {
            return;
        }
        let Some(index) = book
            .displayed
            .index
            .checked_add_signed(if forward { 1 } else { -1 })
            .filter(|&i| i < book.source.len())
        else {
            return;
        };
        if tab != self.active_tab {
            self.select_tab(tab, window, cx);
        }
        self.tabs[tab].land_at_bottom = !forward;
        self.go_to(index, window, cx);
    }

    fn wheel_reading(
        &mut self,
        tab: usize,
        event: &gpui::ScrollWheelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let book = &mut self.tabs[tab];
        if book.source.is_pdf() {
            return;
        }
        let delta = event.delta.pixel_delta(window.line_height());
        if matches!(event.touch_phase, gpui::TouchPhase::Started) {
            book.wheel_turn = None;
        }
        if delta.y == px(0.) || delta.x.abs() > delta.y.abs() {
            return;
        }
        // Ignore momentum after a turn until a new gesture or a pause.
        if event.delta.precise()
            && book
                .wheel_turn
                .is_some_and(|last| last.elapsed() < Duration::from_millis(180))
        {
            book.wheel_turn = Some(Instant::now());
            cx.stop_propagation();
            return;
        }
        let forward = delta.y < px(0.);
        let y = book.scroll.offset().y;
        if book.loading
            || (if forward {
                y <= -book.scroll.max_offset().height
            } else {
                y >= px(0.)
            })
        {
            cx.stop_propagation();
            if !book.loading {
                book.wheel_turn = Some(Instant::now());
                self.scroll_across(tab, forward, window, cx);
            }
        }
    }

    fn queue_position_save(&mut self, cx: &mut Context<Self>) {
        self.queue_tab_save(self.active_tab, cx);
    }

    fn queue_tab_save(&mut self, tab: usize, cx: &mut Context<Self>) {
        if let Some(book) = self.tabs.get_mut(tab) {
            let source = book.source.clone();
            let timer = cx.background_executor().timer(Duration::from_millis(250));
            book.position_save = Some(cx.spawn(async move |reader, cx| {
                timer.await;
                reader
                    .update(cx, |reader, _| {
                        if let Some(book) = reader
                            .tabs
                            .iter_mut()
                            .find(|book| Arc::ptr_eq(&book.source, &source))
                        {
                            book.save_position(&reader.storage);
                        }
                    })
                    .ok();
            }));
        }
    }

    fn save_positions(&mut self) {
        self.save_session();
        for book in &mut self.tabs {
            book.save_position(&self.storage);
        }
        if let Some(active) = self.book()
            && self.tabs.iter().filter(|b| b.path == active.path).count() > 1
        {
            let book = &mut self.tabs[self.active_tab];
            book.last_saved = None;
            book.save_position(&self.storage);
        }
    }

    fn save_settings(&mut self) {
        if let Err(error) = self.storage.save_settings(&self.settings) {
            self.error = Some(format!("Could not save settings. {error}").into());
        }
    }

    fn sidebar_width(&self, window: &Window) -> f32 {
        let limit =
            (f32::from(window.viewport_size().width) - 330.).clamp(MIN_SIDEBAR, MAX_SIDEBAR);
        self.settings.sidebar_width.clamp(MIN_SIDEBAR, limit)
    }

    fn pointer_moved(
        &mut self,
        event: &gpui::MouseMoveEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if event.pressed_button != Some(gpui::MouseButton::Left) {
            self.pointer_released(cx);
        } else if self.seeking.is_some() {
            self.seek_to_pointer(event.position.x, cx);
        } else if let Some((start, width)) = self.resizing {
            let limit =
                (f32::from(window.viewport_size().width) - 330.).clamp(MIN_SIDEBAR, MAX_SIDEBAR);
            self.settings.sidebar_width =
                (width + f32::from(event.position.x - start)).clamp(MIN_SIDEBAR, limit);
            cx.notify();
        } else if self.selecting {
            self.update_selection(event.position, true, false, cx);
        }
    }

    fn pointer_released(&mut self, cx: &mut Context<Self>) {
        self.selecting = false;
        if self.seeking.take().is_some() {
            cx.notify();
        }
        if self.resizing.take().is_some() {
            self.save_settings();
            cx.notify();
        }
    }

    fn clear_selection(&mut self) {
        self.selection_menu = None;
        self.seeking = None;
        self.selecting = false;
        self.selection = None;
    }

    fn update_selection(
        &mut self,
        point: Point<Pixels>,
        dragging: bool,
        extend: bool,
        cx: &mut Context<Self>,
    ) {
        if (dragging || extend) && self.extend_pdf(point, cx) {
            return;
        }
        let location = self.book().and_then(|book| {
            book.geometry.location(
                book.displayed.index,
                book.displayed.content.as_ref().ok()?,
                point,
                dragging,
            )
        });
        if let Some(end) = location {
            let anchor = self
                .selection
                .filter(|_| dragging || extend)
                .map_or(end, |selection| selection.anchor);
            self.selecting = true;
            self.selection = Some(Selection { anchor, end });
            cx.notify();
        } else if !dragging {
            self.selecting = false;
            self.selection = None;
            cx.notify();
        }
    }

    fn seek_to_pointer(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some(book) = self.book() else { return };
        let Some(track) = book.geometry.track.get() else {
            return;
        };
        if book.loading || book.source.len() <= 1 || track.size.width <= px(0.) {
            return;
        }
        let fraction = f32::from(x - track.left()) / f32::from(track.size.width);
        let index = seek_index(fraction, book.source.len());
        if self.seeking != Some(index) {
            self.seeking = Some(index);
            cx.notify();
        }
    }

    fn finish_pointer(
        &mut self,
        event: &gpui::MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.seeking.is_some() {
            self.seek_to_pointer(event.position.x, cx);
            if let Some(index) = self.seeking.take() {
                self.go_to(index, window, cx);
                cx.notify();
            }
        } else if self.selecting {
            self.update_selection(event.position, true, false, cx);
        }
        self.pointer_released(cx);
    }

    fn show_selection_menu(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.selecting = false;
        self.selection_menu = self
            .selection
            .filter(|s| s.anchor != s.end)
            .map(|_| SelectionMenu {
                position,
                active: None,
            });
        cx.notify();
    }

    fn menu_action(&mut self, action: &MenuAction, window: &mut Window, cx: &mut Context<Self>) {
        if action == &MenuAction::Dismiss {
            if self.diagram.is_none() && self.selection_menu.is_none() && self.seeking.is_none() {
                self.focus_mode = false;
                self.contents_overlay = false;
            }
            self.diagram = None;
            self.seeking = None;
            self.selection_menu = None;
        } else if let Some(menu) = &mut self.selection_menu {
            let count = COPY_OPTIONS.len();
            match action {
                MenuAction::Up => {
                    menu.active = Some((menu.active.unwrap_or(0) + count - 1) % count)
                }
                MenuAction::Down => menu.active = Some(menu.active.map_or(0, |i| (i + 1) % count)),
                MenuAction::Choose => {
                    let format = COPY_OPTIONS[menu.active.unwrap_or(0)].1;
                    self.selection_action(format, window, cx);
                }
                MenuAction::Dismiss => unreachable!(),
            }
        } else {
            match action {
                MenuAction::Up => self.scroll_reading(1., false, window, cx),
                MenuAction::Down => self.scroll_reading(-1., false, window, cx),
                _ => {}
            }
            return;
        }
        cx.notify();
    }

    fn copy_selection(&mut self, format: CopyFormat, cx: &mut Context<Self>) {
        if self.selection_menu.take().is_some() {
            cx.notify();
        }
        let (Some(selection), Some(book)) = (self.selection, self.book()) else {
            return;
        };
        let mut text = book.selection_text(selection);
        if text.is_empty() {
            return;
        }
        if !matches!(format, CopyFormat::Plain) {
            let location = if book.source.is_pdf() && selection.last_block() > 0 {
                format!(
                    "Pages {}–{}",
                    book.displayed.index + 1,
                    book.displayed.index + selection.last_block() + 1
                )
            } else {
                book.location_label(book.displayed.index)
            };
            text = format_excerpt(format, &text, &book.title, &location);
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    fn select_all_text(&mut self, cx: &mut Context<Self>) {
        self.selection = self
            .book()
            .and_then(|book| book.displayed.content.as_ref().ok())
            .and_then(Selection::all);
        cx.notify();
    }

    fn prepare_to_close(&mut self, cx: &mut Context<Self>) {
        self.pointer_released(cx);
        self.save_positions();
        if let Some(settings) = self.settings_window.take() {
            settings
                .update(cx, |_, window, _| window.remove_window())
                .ok();
        }
    }
}

fn set_menus(cx: &mut App) {
    cx.set_menus(vec![
        Menu {
            name: "Book Reader".into(),
            items: vec![
                MenuItem::action("Settings…", ShowPreferences),
                MenuItem::separator(),
                MenuItem::action("Quit Book Reader", Quit),
            ],
        },
        Menu {
            name: "File".into(),
            items: vec![
                MenuItem::action("Open Book…", OpenBook),
                MenuItem::action("Quick Open…", QuickOpen),
                MenuItem::action("Close Tab", CloseTab),
                MenuItem::action("Close Window", CloseWindow),
            ],
        },
        Menu {
            name: "Edit".into(),
            items: vec![
                MenuItem::action("Copy", CopySelection),
                MenuItem::action("Copy Options", CopyOptions),
                MenuItem::action("Select All", SelectAllText),
            ],
        },
        Menu {
            name: "View".into(),
            items: vec![
                MenuItem::action("Find in Book…", FindInBook),
                MenuItem::action("Ask ChatGPT…", AskChat),
                MenuItem::action("Bookmark This Place", Bookmark),
                MenuItem::action("Notebook…", ShowNotebook),
                MenuItem::action("Back", GoBack),
                MenuItem::action("Forward", GoForward),
                MenuItem::action("Toggle Split View", ToggleSplit),
                MenuItem::action("Toggle Contents", ToggleContents),
                MenuItem::action("Focus Mode", ToggleFocus),
                MenuItem::action("Trim PDF Margins", ToggleTrim),
                MenuItem::separator(),
                MenuItem::action("Zoom In", ZoomIn),
                MenuItem::action("Zoom Out", ZoomOut),
                MenuItem::action("Reset Zoom", ResetZoom),
                MenuItem::separator(),
                MenuItem::action("Previous", Previous),
                MenuItem::action("Next", Next),
            ],
        },
    ]);
}

fn main() {
    let path = std::env::args_os().nth(1).map(PathBuf::from);
    let app = Application::new().with_assets(icons::Assets);
    app.on_reopen(|cx| show_reader(cx, None));
    app.run(move |cx: &mut App| {
        shortcuts::install(cx, &Storage::local().settings().shortcuts);
        cx.on_action(|_: &Quit, cx| cx.quit());
        show_reader(cx, path);
    });
}

fn show_reader(cx: &mut App, path: Option<PathBuf>) {
    if let Some(handle) = cx
        .windows()
        .into_iter()
        .find_map(|h| h.downcast::<Reader>())
    {
        handle
            .update(cx, |_, window, _| window.activate_window())
            .ok();
        return;
    }
    let session = Storage::local().session();
    let [width, height] = session.window_size.unwrap_or([1080., 780.]);
    let bounds = Bounds::centered(None, size(px(width.max(620.)), px(height.max(440.))), cx);
    let window = cx.open_window(
        WindowOptions {
            // Keep tab drags outside the native macOS window drag region.
            titlebar: Some(TitlebarOptions {
                title: Some("Book Reader".into()),
                appears_transparent: false,
                traffic_light_position: None,
            }),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(620.), px(440.))),
            ..Default::default()
        },
        |window, cx| {
            cx.new(|cx| {
                let mut reader = Reader::new(window, cx);
                reader.restore(session, path, window, cx);
                reader
            })
        },
    );

    match window {
        Ok(_) => cx.activate(true),
        Err(error) => {
            eprintln!("Could not open Book Reader: {error:#}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_moves_preserve_active_and_split_indices() {
        for from in 0..5 {
            for to in 0..5 {
                let mut tabs = vec![0, 1, 2, 3, 4];
                let moved = tabs.remove(from);
                tabs.insert(to, moved);
                for i in 0..5 {
                    assert_eq!(tabs[moved_index(i, from, to)], i);
                }
            }
        }
    }

    #[test]
    fn seek_snaps_to_nearest_page_and_clamps_outside_the_track() {
        assert_eq!(seek_index(-0.2, 46), 0);
        assert_eq!(seek_index(13. / 45., 46), 13);
        assert_eq!(seek_index(0.5, 3), 1);
        assert_eq!(seek_index(1.2, 46), 45);
        assert_eq!(seek_index(0.8, 1), 0);
    }

    #[test]
    fn study_actions_keep_the_exact_selection_and_location() {
        let excerpt = "  let π = 3.14;\n\n  print(π)";
        assert_eq!(
            format_excerpt(CopyFormat::Source, excerpt, "Notes", "Page 7"),
            format!("{excerpt}\n\n— Notes · Page 7")
        );
        let prompt = format_excerpt(CopyFormat::Study, excerpt, "Notes", "Section 5 · Math");
        assert!(prompt.contains("Notes (Section 5 · Math)"));
        assert!(prompt.ends_with(excerpt));
    }
}
