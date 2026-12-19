use super::*;
use crate::{
    chatgpt::Connection,
    notebook::{Notebook, Turn},
    view::button,
};
use gpui::{Entity, ScrollHandle, SharedString};

pub(super) struct Chat {
    connection: Entity<Connection>,
    log: Notebook,
    title: SharedString,
    history: Vec<Turn>,
    attached: String,
    pending: Option<Turn>,
    scroll: ScrollHandle,
    ready: bool,
    error: Option<String>,
}

impl Reader {
    pub fn close_focused_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.chat_open
            && self
                .chats
                .values()
                .any(|editor| editor.read(cx).focus.is_focused(window))
        {
            self.chat_open = false;
            self.focus.focus(window);
            cx.notify();
            return true;
        }
        false
    }

    pub fn ask_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.is_some() || self.book().is_none() {
            return;
        }
        self.diagram = None;
        self.selection_menu = None;
        let excerpt = self
            .book()
            .zip(self.selection)
            .map(|(b, s)| b.selection_text(s))
            .filter(|s| !s.trim().is_empty());
        self.focus_mode = false;
        self.chat_open = true;
        if let Some(editor) = self.chat_editor(cx) {
            editor.update(cx, |p, cx| {
                if let Mode::Chat(chat) = &mut p.mode
                    && let Some(text) = excerpt
                {
                    chat.attached = text;
                }
                p.focus.focus(window);
                cx.notify();
            });
        }
        cx.notify();
    }

    pub fn chat_editor(&mut self, cx: &mut Context<Self>) -> Option<Entity<Picker>> {
        if !self.chat_open {
            return None;
        }
        let book = self.book()?;
        let key = (self.settings.notes_dir.clone(), book.path.clone());
        if let Some(editor) = self.chats.get(&key) {
            return Some(editor.clone());
        }
        let title = book.title.clone();
        let log = Notebook::for_path(&key.0, &key.1);
        let source = log.clone();
        let read = cx.background_spawn(async move { source.chat() });
        let colors = self.settings.colors();
        let reader = cx.weak_entity();
        let connection = self.connection.clone();
        let editor = cx.new(|cx: &mut Context<Picker>| {
            cx.observe(&connection, |_, _, cx| cx.notify()).detach();
            cx.spawn(async move |p, cx| {
                let result = read.await;
                p.update(cx, |p, cx| {
                    if let Mode::Chat(chat) = &mut p.mode {
                        match result {
                            Ok(history) => {
                                chat.history = history;
                                chat.ready = true;
                                chat.scroll.scroll_to_bottom();
                            }
                            Err(_) => chat.error = Some(
                                "Cannot read chat.md. Check the notes folder and reopen the book."
                                    .into(),
                            ),
                        }
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
            Picker::base(
                reader,
                colors,
                cx.focus_handle(),
                Mode::Chat(Box::new(Chat {
                    connection,
                    log,
                    title,
                    history: vec![],
                    attached: String::new(),
                    pending: None,
                    scroll: ScrollHandle::new(),
                    ready: false,
                    error: None,
                })),
            )
        });
        self.chats.insert(key, editor.clone());
        Some(editor)
    }
}

enum Update {
    Delta(String),
    Finished(Result<(), String>),
    Failed(String),
}

impl Picker {
    pub fn chat_pending(&self) -> bool {
        matches!(&self.mode, Mode::Chat(chat) if chat.pending.is_some())
    }

    pub(super) fn send_question(&mut self, cx: &mut Context<Self>) {
        let Mode::Chat(chat) = &mut self.mode else {
            return;
        };
        if !chat.ready || chat.pending.is_some() || self.query.trim().is_empty() {
            return;
        }
        let Some(sender) = chat.connection.read(cx).sender() else {
            chat.error = Some("Connect your ChatGPT account before sending.".into());
            cx.notify();
            return;
        };
        if self.query.len() + chat.attached.len() > 32000 {
            chat.error =
                Some("The question and passage are too long. Select a shorter passage.".into());
            cx.notify();
            return;
        }
        let mut turn = Turn {
            question: self.query.trim().to_owned(),
            excerpt: std::mem::take(&mut chat.attached),
            answer: String::new(),
        };
        self.query.clear();
        self.selected = 0..0;
        self.marked = None;
        chat.pending = Some(turn.clone());
        chat.scroll.scroll_to_bottom();
        chat.error = None;
        let history = chat.history[chat.history.len().saturating_sub(6)..].to_vec();
        let log = chat.log.clone();
        let title = chat.title.clone();
        let (tx, rx) = async_channel::unbounded();
        cx.background_spawn(async move {
            let result = sender.ask(&history, &turn, |delta| {
                let _ = tx.try_send(Update::Delta(delta.to_string()));
            });
            let status = match result {
                Ok(answer) => {
                    turn.answer = answer;
                    Update::Finished(log.save_turn(&title, &turn).map_err(|_| {
                        "Could not write chat.md. Copy the reply before closing.".into()
                    }))
                }
                Err(error) => Update::Failed(error),
            };
            let _ = tx.try_send(status);
        })
        .detach();
        cx.spawn(async move |p, cx| {
            while let Ok(update) = rx.recv().await {
                if p.update(cx, |p, cx| {
                    let Mode::Chat(chat) = &mut p.mode else {
                        return;
                    };
                    let Some(mut pending) = chat.pending.take() else {
                        return;
                    };
                    match update {
                        Update::Delta(text) => {
                            pending.answer.push_str(&text);
                            chat.pending = Some(pending);
                        }
                        Update::Finished(saved) => {
                            chat.history.push(pending);
                            chat.error = saved.err();
                        }
                        Update::Failed(e) => {
                            chat.error = Some(e);
                            p.query = pending.question;
                            p.selected = p.query.len()..p.query.len();
                            if chat.attached.is_empty() {
                                chat.attached = pending.excerpt;
                            }
                        }
                    }
                    chat.scroll.scroll_to_bottom();
                    cx.notify();
                })
                .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    pub(super) fn dismiss_chat(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.reader
            .update(cx, |r, cx| {
                r.chat_open = false;
                r.focus.focus(window);
                cx.notify();
            })
            .ok();
    }

    pub(super) fn render_chat(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let c = self.colors;
        let Mode::Chat(chat) = &self.mode else {
            unreachable!()
        };
        let waiting = chat.pending.is_some();
        let connected = chat.connection.read(cx).sender().is_some();
        let can_send = connected && chat.ready && !waiting && !self.query.trim().is_empty();
        let mut messages = div()
            .id("conversation")
            .overflow_y_scroll()
            .track_scroll(&chat.scroll)
            .flex_1()
            .min_h_0()
            .px_4();
        if chat.history.is_empty() && !waiting {
            let hint = "Select a passage and choose Ask ChatGPT, or type a question below. This conversation is saved with the book in chat.md.";
            messages = messages.child(
                div()
                    .py_5()
                    .text_color(rgb(c.muted))
                    .line_height(c.ui_px(20.))
                    .child(hint),
            );
        }
        for (i, t) in chat.history.iter().chain(chat.pending.iter()).enumerate() {
            let answer = t.answer.clone();
            messages = messages.child(
                div()
                    .id(("turn", i))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .py_3()
                    .line_height(c.ui_px(20.))
                    .child(
                        div()
                            .rounded_lg()
                            .p_3()
                            .bg(rgb(c.question))
                            .text_color(rgb(c.question_text))
                            .when(!t.excerpt.is_empty(), |el| {
                                el.child(
                                    div()
                                        .mb_2()
                                        .text_size(c.ui_px(12.))
                                        .truncate()
                                        .text_color(rgb(c.muted))
                                        .child(t.excerpt.replace('\n', " ")),
                                )
                            })
                            .child(t.question.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .items_center()
                            .text_color(rgb(c.accent))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("ChatGPT")
                            .child(
                                button(
                                    c,
                                    "copy-reply",
                                    "Copy",
                                    !answer.is_empty(),
                                    false,
                                    move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            answer.clone(),
                                        ))
                                    },
                                )
                                .text_size(c.ui_px(11.))
                                .h(px(23.)),
                            ),
                    )
                    .child(if t.answer.is_empty() {
                        "Thinking…".to_owned()
                    } else {
                        t.answer.clone()
                    }),
            );
        }
        let mut sidebar = self
            .controls(cx)
            .occlude()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .bg(rgb(c.chat))
            .border_l_1()
            .border_color(rgb(c.border))
            .text_color(rgb(c.chat_text))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(c.border))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("Ask ChatGPT"),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(c.ui_px(11.))
                                    .text_color(rgb(c.muted))
                                    .child(chat.title.clone()),
                            ),
                    )
                    .child(button(
                        c,
                        "dismiss-chat",
                        "Close",
                        true,
                        false,
                        cx.listener(|p, _, w, cx| p.dismiss_chat(w, cx)),
                    )),
            )
            .child(messages)
            .child(
                div()
                    .flex_none()
                    .p_2()
                    .border_t_1()
                    .border_color(rgb(c.border))
                    .child(chat.connection.clone()),
            )
            .children(
                chat.error
                    .clone()
                    .map(|e| div().px_3().py_1().text_color(rgb(c.error_text)).child(e)),
            );
        if !chat.attached.is_empty() {
            sidebar = sidebar.child(
                div()
                    .flex_none()
                    .mx_2()
                    .px_2()
                    .rounded_md()
                    .bg(rgb(c.question))
                    .text_color(rgb(c.question_text))
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(format!("“{}”", chat.attached.replace('\n', " "))),
                    )
                    .child(button(
                        c,
                        "clear-quote",
                        "Remove",
                        true,
                        false,
                        cx.listener(|p, _, _, cx| {
                            if let Mode::Chat(chat) = &mut p.mode {
                                chat.attached.clear();
                                cx.notify();
                            }
                        }),
                    )),
            );
        }
        if !waiting {
            sidebar = sidebar.child(self.input(cx));
        }
        let notice =
            "Sends your question, attached passage and up to 6 recent exchanges to OpenAI.";
        let send = button(
            c,
            "send",
            if waiting { "Sending…" } else { "Send" },
            can_send,
            can_send,
            cx.listener(|p, _, _, cx| p.send_question(cx)),
        );
        sidebar
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(c.ui_px(11.))
                            .text_color(rgb(c.muted))
                            .child(notice),
                    )
                    .child(send),
            )
            .into_any_element()
    }
}
