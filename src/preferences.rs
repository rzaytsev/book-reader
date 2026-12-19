use gpui::{
    Bounds, Context, FocusHandle, PathPromptOptions, Render, SharedString, TitlebarOptions,
    WeakEntity, Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb, size,
};

use crate::{
    CloseWindow, Reader,
    icons::icon,
    settings::{Settings, Theme, abbreviated},
    view::button,
};

#[path = "font_editor.rs"]
mod font_editor;
#[path = "theme_editor.rs"]
mod theme_editor;

#[derive(Clone, Copy, PartialEq)]
enum Page {
    General,
    Colors,
    Fonts,
    Keyboard,
}

pub struct Preferences {
    reader: WeakEntity<Reader>,
    connection: gpui::Entity<crate::chatgpt::Connection>,
    settings: Settings,
    focus: FocusHandle,
    picking: bool,
    page: Page,
    editor: theme_editor::Editor,
    fonts: font_editor::FontPicker,
    recording: Option<&'static str>,
    _capture: gpui::Subscription,
    error: Option<SharedString>,
}

impl Reader {
    pub fn show_preferences(&mut self, cx: &mut Context<Self>) {
        if let Some(window) = self.settings_window
            && window
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        {
            return;
        }

        let settings = self.settings.clone();
        let reader = cx.weak_entity();
        let connection = self.connection.clone();
        let bounds = Bounds::centered(None, size(px(620.), px(570.)), cx);
        match cx.open_window(
            WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("Book Reader Settings".into()),
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(510.), px(440.))),
                ..Default::default()
            },
            |window, cx| {
                cx.new(|cx: &mut Context<Preferences>| {
                    let focus = cx.focus_handle();
                    focus.focus(window);
                    let target = cx.weak_entity();
                    let capture = cx.intercept_keystrokes(move |event, window, cx| {
                        let Some(entity) = target.upgrade() else {
                            return;
                        };
                        let prefs = entity.read(cx);
                        if !prefs.focus.is_focused(window) {
                            return;
                        }
                        if prefs.page == Page::Colors && prefs.editor.captures(&event.keystroke) {
                            cx.stop_propagation();
                            entity.update(cx, |prefs, cx| prefs.edit_hex(&event.keystroke, cx));
                        } else if prefs.page == Page::Fonts
                            && prefs.fonts.captures(&event.keystroke)
                        {
                            cx.stop_propagation();
                            entity.update(cx, |prefs, cx| prefs.filter_fonts(&event.keystroke, cx));
                        } else if prefs.recording.is_some() {
                            cx.stop_propagation();
                            entity.update(cx, |prefs, cx| prefs.record(&event.keystroke, cx));
                        }
                    });
                    Preferences {
                        page: Page::General,
                        editor: Default::default(),
                        fonts: Default::default(),
                        recording: None,
                        _capture: capture,
                        reader,
                        connection,
                        settings,
                        focus,
                        picking: false,
                        error: None,
                    }
                })
            },
        ) {
            Ok(window) => self.settings_window = Some(window),
            Err(error) => {
                self.error = Some(format!("Could not open Settings. {error}").into());
                cx.notify();
            }
        }
    }
}

impl Preferences {
    fn apply(&mut self, change: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        let saved = self.reader.update(cx, |reader, cx| {
            let mut settings = reader.settings.clone();
            change(&mut settings);
            reader.storage.save_settings(&settings)?;
            if reader.settings.directories != settings.directories {
                reader.library = None;
            }
            if reader.settings.notes_dir != settings.notes_dir {
                for book in &mut reader.tabs {
                    book.notebook =
                        crate::notebook::Notebook::open(&settings.notes_dir, &book.path);
                }
            }
            if settings.shortcuts != reader.settings.shortcuts {
                crate::shortcuts::install(cx, &settings.shortcuts);
            }
            if reader.settings.colors() != settings.colors()
                || reader.settings.interface_font != settings.interface_font
            {
                let colors = settings.colors();
                reader.connection.update(cx, |session, cx| {
                    session.colors = colors;
                    cx.notify();
                });
                for chat in reader.chats.values().chain(reader.picker.iter()) {
                    chat.update(cx, |editor, cx| {
                        editor.colors = colors;
                        cx.notify();
                    });
                }
            }
            reader.settings = settings.clone();
            cx.notify();
            Ok::<_, anyhow::Error>(settings)
        });
        match saved {
            Ok(Ok(settings)) => {
                self.settings = settings;
                self.error = None;
            }
            Ok(Err(error)) => self.error = Some(format!("Could not save settings. {error}").into()),
            Err(_) => self.error = Some("The reader window is closed.".into()),
        }
        cx.notify();
    }

    fn add_directory(&mut self, notes: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.picking {
            return;
        }
        self.picking = true;
        let reply = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: !notes,
            prompt: Some(
                if notes {
                    "Use for Notes"
                } else {
                    "Add Folders"
                }
                .into(),
            ),
        });
        cx.spawn_in(window, async move |preferences, cx| {
            let paths = reply.await;
            preferences
                .update_in(cx, |preferences, window, cx| {
                    preferences.picking = false;
                    preferences.focus.focus(window);
                    match paths {
                        Ok(Ok(Some(paths))) => preferences.apply(
                            |settings| {
                                for path in paths {
                                    if notes {
                                        settings.notes_dir = path;
                                        break;
                                    }
                                    if !settings.directories.contains(&path) {
                                        settings.directories.push(path);
                                    }
                                }
                            },
                            cx,
                        ),
                        Ok(Ok(None)) => cx.notify(),
                        _ => {
                            preferences.error = Some("Could not open the folder picker.".into());
                            cx.notify();
                        }
                    }
                })
                .ok();
        })
        .detach();
        cx.notify();
    }
}

impl Render for Preferences {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The navigation and color editor must stay legible even with a
        // custom palette that sets text and background to the same value.
        let preset = self.settings.theme.colors();
        let colors = if matches!(self.page, Page::Colors | Page::Fonts) {
            preset
        } else {
            self.settings.colors()
        };
        let root = div()
            .id("preferences")
            .key_context("BookSettings")
            .track_focus(&self.focus)
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .size_full()
            .overflow_hidden()
            .bg(rgb(colors.paper))
            .text_color(rgb(colors.ink))
            .font_family(self.settings.interface_font.clone())
            .text_size(colors.ui_px(13.))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .p_3()
                    .gap_1()
                    .border_b_1()
                    .font_family(crate::settings::UI_FONT)
                    .bg(rgb(preset.paper))
                    .text_color(rgb(preset.ink))
                    .border_color(rgb(preset.border))
                    .children(
                        [
                            ("general", "General", Page::General),
                            ("colors", "Colors", Page::Colors),
                            ("fonts", "Fonts", Page::Fonts),
                            ("keyboard", "Keyboard", Page::Keyboard),
                        ]
                        .map(|(id, label, page)| {
                            button(
                                preset,
                                id,
                                label,
                                true,
                                self.page == page,
                                cx.listener(move |p, _, _, cx| {
                                    if p.page == page {
                                        return;
                                    }
                                    p.page = page;
                                    if page == Page::Fonts {
                                        p.fonts.open();
                                    }
                                    p.recording = None;
                                    p.error = None;
                                    p.editor.load(&p.settings);
                                    cx.notify();
                                }),
                            )
                        }),
                    )
                    .child(div().flex_1())
                    .when(matches!(self.page, Page::Colors | Page::Fonts), |el| {
                        el.child(button(
                            preset,
                            "show-config",
                            "Show settings.json",
                            true,
                            false,
                            cx.listener(|p, _, _, cx| {
                                let Some(reader) = p.reader.upgrade() else {
                                    return;
                                };
                                let storage = reader.read(cx).storage.clone();
                                let path = storage.settings_path();
                                if !path.exists()
                                    && let Err(error) =
                                        storage.save_settings(&reader.read(cx).settings)
                                {
                                    p.error = Some(
                                        format!("Could not create settings.json. {error}").into(),
                                    );
                                    cx.notify();
                                    return;
                                }
                                cx.reveal_path(&path);
                            }),
                        ))
                    })
                    .when(self.page == Page::Keyboard, |el| {
                        el.child(button(
                            preset,
                            "reset-all",
                            "Restore Defaults",
                            !self.settings.shortcuts.is_empty(),
                            false,
                            cx.listener(|p, _, _, cx| {
                                p.recording = None;
                                p.apply(|s| s.shortcuts.clear(), cx);
                            }),
                        ))
                    }),
            );
        let root = root.children(self.error.clone().map(|error| {
            div()
                .flex_none()
                .px_4()
                .py_2()
                .bg(rgb(colors.error_background))
                .text_color(rgb(colors.error_text))
                .child(error)
        }));
        if self.page == Page::Colors {
            return root.child(self.color_page(cx));
        }
        if self.page == Page::Fonts {
            return root.child(self.font_page(cx));
        }
        if self.page == Page::Keyboard {
            return root.child(self.keyboard_page(cx));
        }
        root.child(div().id("general-scroll").overflow_y_scroll().flex_1().min_h_0().child(div().p_6().flex().flex_col()
            .gap_7()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(17.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Theme"),
                    )
                    .child(div().flex().gap_2().children(Theme::ALL.map(|theme| {
                        let sample = self.settings.palette(theme);
                        let selected = theme == self.settings.theme;
                        div()
                            .id(theme.label())
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .cursor_pointer()
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.apply(|settings| settings.theme = theme, cx)
                            }))
                            .child(
                                div()
                                    .h(px(76.))
                                    .rounded_lg()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(rgb(sample.paper))
                                    .text_color(rgb(sample.ink))
                                    .font_family(self.settings.book_font.clone())
                                    .text_size(px(30.))
                                    .child("Aa")
                                    .border_1()
                                    .border_color(rgb(colors.border))
                                    .when(selected, |el| {
                                        el.border_2().border_color(rgb(colors.accent))
                                    })
                                    .hover(move |el| el.border_color(rgb(colors.accent))),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap_1()
                                    .items_center()
                                    .justify_center()
                                    .when(selected, |el| {
                                        el.font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(colors.accent))
                                            .child(icon("check", 14., colors.accent))
                                    })
                                    .child(theme.label()),
                            )
                    }))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(17.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("Study notes"),
                            )
                            .child(
                                div()
                                    .mt_1()
                                    .truncate()
                                    .text_color(rgb(colors.muted))
                                    .child(crate::settings::abbreviated(&self.settings.notes_dir)),
                            ),
                    )
                    .child(button(
                        colors,
                        "choose-notes",
                        "Choose Folder…",
                        !self.picking,
                        false,
                        cx.listener(|view, _, window, cx| view.add_directory(true, window, cx)),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(17.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("Library folders"),
                            )
                            .child(button(
                                colors,
                                "add-folder",
                                "Add Folders…",
                                !self.picking,
                                false,
                                cx.listener(|view, _, window, cx| {
                                    view.add_directory(false, window, cx)
                                }),
                            )),
                    )
                    .child(
                        div()
                            .text_color(rgb(colors.muted))
                            .child(format!("{} searches these folders and their subfolders.",self.settings.shortcut("library"))),
                    )
                    .child(
                        div()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(colors.border))
                            .bg(rgb(colors.panel))
                            .children(self.settings.directories.is_empty().then(|| {
                                div()
                                    .p_3()
                                    .text_color(rgb(colors.muted))
                                    .child("Add a folder to find books.")
                            }))
                            .children(self.settings.directories.iter().enumerate().map(
                                |(index, path)| {
                                    let path_to_remove = path.clone();
                                    div()
                                        .h(px(43.))
                                        .px_3()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .when(index > 0, |row| {
                                            row.border_t_1().border_color(rgb(colors.border))
                                        })
                                        .child(icon("folder", 16., colors.muted))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .child(abbreviated(path)),
                                        )
                                        .child(button(
                                            colors,
                                            "remove-folder",
                                            "Remove",
                                            true,
                                            false,
                                            cx.listener(move |view, _, _, cx| {
                                                view.apply(
                                                    |settings| {
                                                        settings
                                                            .directories
                                                            .retain(|path| path != &path_to_remove);
                                                    },
                                                    cx,
                                                )
                                            }),
                                        ))
                                        .id(index)
                                },
                            )),
                    ),
            )
            .child(div().flex().flex_col().gap_2()
                .child(div().text_size(px(17.)).font_weight(gpui::FontWeight::SEMIBOLD).child("ChatGPT"))
                .child(div().text_color(rgb(colors.muted)).child("Use your ChatGPT plan to ask questions or translate selected text."))
                .child(self.connection.clone()))
        ))
    }
}

impl Preferences {
    fn record(&mut self, stroke: &gpui::Keystroke, cx: &mut Context<Self>) {
        if stroke.key == "escape" && !stroke.modifiers.modified() {
            self.recording = None;
            self.error = None;
            cx.notify();
            return;
        }
        let value = stroke.unparse();
        if stroke.key.is_empty()
            || value.contains(char::is_whitespace)
            || gpui::Keystroke::parse(&value).is_err()
        {
            return;
        }
        if let Some(id) = self.recording {
            if id == "confirm"
                && !stroke.modifiers.platform
                && !stroke.modifiers.control
                && (stroke.key.chars().count() == 1 || stroke.key == "space")
            {
                self.error = Some(
                    "Use a non-typing key or add Command or Control to avoid sending while typing."
                        .into(),
                );
                cx.notify();
                return;
            }
            self.set_shortcut(id, value, cx);
        }
    }

    fn set_shortcut(&mut self, id: &'static str, value: String, cx: &mut Context<Self>) {
        let Some(k) = crate::shortcuts::KEYS.iter().find(|k| k.id == id) else {
            return;
        };
        if let Some(label) = k.conflict(&value, &self.settings.shortcuts) {
            self.error =
                Some(format!("Already assigned to {label}. Choose another shortcut.").into());
            cx.notify();
            return;
        }
        self.recording = None;
        self.apply(
            |s| {
                if value == k.default {
                    s.shortcuts.remove(id);
                } else {
                    s.shortcuts.insert(id.into(), value);
                }
            },
            cx,
        );
    }

    fn keyboard_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.settings.colors();
        div()
            .id("keys")
            .overflow_y_scroll()
            .min_h_0()
            .flex_1()
            .px_4()
            .child(
                div()
                    .py_3()
                    .text_color(rgb(c.muted))
                    .child("Click a shortcut, then press new keys. Escape cancels."),
            )
            .children(crate::shortcuts::KEYS.iter().map(|k| {
                let id = k.id;
                let active = self.recording == Some(id);
                let heading = match id {
                    "open" => Some("Books and windows"),
                    "find" => Some("Study"),
                    "back" => Some("Reading"),
                    "tab1" => Some("Tabs"),
                    "confirm" => Some("Panels and text input"),
                    "review" => Some("Flashcards"),
                    _ => None,
                };
                div()
                    .id(id)
                    .children(heading.map(|text| {
                        div()
                            .mt_3()
                            .mb_2()
                            .text_color(rgb(c.accent))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(text)
                    }))
                    .child(
                        div()
                            .border_t_1()
                            .border_color(rgb(c.border))
                            .flex()
                            .items_center()
                            .h(px(43.))
                            .gap_2()
                            .child(div().flex_1().child(k.label))
                            .child(
                                button(
                                    c,
                                    "record",
                                    if active {
                                        "Press keys…".into()
                                    } else {
                                        self.settings.shortcut(id)
                                    },
                                    true,
                                    active,
                                    cx.listener(move |p, _, window, cx| {
                                        p.focus.focus(window);
                                        p.error = None;
                                        p.recording = (!active).then_some(id);
                                        cx.notify();
                                    }),
                                )
                                .w(px(126.))
                                .bg(rgb(if active {
                                    c.active
                                } else {
                                    c.panel
                                })),
                            )
                            .child(button(
                                c,
                                "reset",
                                "Reset",
                                self.settings.shortcuts.contains_key(id),
                                false,
                                cx.listener(move |p, _, _, cx| {
                                    p.set_shortcut(id, k.default.into(), cx)
                                }),
                            )),
                    )
            }))
    }
}
