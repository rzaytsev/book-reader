use crate::{CloseWindow, MenuAction, Reader, settings::Colors, view::button};
use gpui::{
    Bounds, ClipboardItem, Context, FocusHandle, Render, TitlebarOptions, Window, WindowBounds,
    WindowOptions, div, prelude::*, px, rgb, size,
};

struct Translation {
    focus: FocusHandle,
    colors: Colors,
    interface_font: gpui::SharedString,
    model: String,
    language: &'static str,
    result: Option<Result<String, String>>,
}

impl Reader {
    pub fn translate_selection(&mut self, cx: &mut Context<Self>) {
        let Some((book, selection)) = self.book().zip(self.selection) else {
            return;
        };
        let text = book.selection_text(selection);
        if text.trim().is_empty() {
            return;
        }
        if text.len() > 32000 {
            self.error = Some("Select a shorter passage to translate.".into());
            return;
        }
        let Some((sender, model, language)) = self.connection.read(cx).translator() else {
            self.error =
                Some("Connect ChatGPT in Settings → General, then choose Translate again.".into());
            self.show_preferences(cx);
            return;
        };
        let connection = self.connection.clone();
        let interface_font = self.settings.interface_font.clone();
        let reader = cx.weak_entity();
        let colors = self.settings.colors();
        let bounds = Bounds::centered(None, size(px(540.), px(410.)), cx);
        let popup = cx.open_window(
            WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("Translation".into()),
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(370.), px(240.))),
                ..Default::default()
            },
            |window, cx| {
                cx.new(|cx: &mut Context<Translation>| {
                    cx.observe(&connection, move |view, connection, cx| {
                        if let Some(reader) = reader.upgrade() {
                            view.interface_font = reader.read(cx).settings.interface_font.clone();
                        }
                        view.colors = connection.read(cx).colors;
                        cx.notify();
                    })
                    .detach();
                    let focus = cx.focus_handle();
                    focus.focus(window);
                    let task =
                        cx.background_spawn(async move { sender.translate(language, &text) });
                    cx.spawn(async move |view, cx| {
                        let result = task.await;
                        view.update(cx, |view, cx| {
                            view.result = Some(result);
                            cx.notify();
                        })
                        .ok();
                    })
                    .detach();
                    Translation {
                        focus,
                        colors,
                        interface_font,
                        model,
                        language,
                        result: None,
                    }
                })
            },
        );
        match popup {
            Ok(popup) => cx.defer(move |cx| {
                popup
                    .update(cx, |_, window, _| window.activate_window())
                    .ok();
            }),
            Err(_) => self.error = Some("Could not open the translation window.".into()),
        }
    }
}

fn split_translation(answer: &str) -> (&str, &str) {
    let (text, terms) = answer.rsplit_once("\n<glossary>").unwrap_or((answer, ""));
    (text.trim(), terms.trim())
}

impl Render for Translation {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let c = self.colors;
        let mut body = div()
            .id("translated-text")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_5()
            .text_size(c.ui_px(16.))
            .line_height(c.ui_px(25.));
        let mut copy = None;
        match &self.result {
            None => body = body.text_color(rgb(c.muted)).child("Translating…"),
            Some(Err(error)) => body = body.text_color(rgb(c.error_text)).child(error.clone()),
            Some(Ok(answer)) => {
                let (text, terms) = split_translation(answer);
                copy = Some(text.to_owned());
                body = body.child(div().child(text.to_owned()));
                if !terms.is_empty() {
                    body = body.child(
                        div()
                            .mt_5()
                            .border_t_1()
                            .border_color(rgb(c.border))
                            .pt_4()
                            .text_size(c.ui_px(14.))
                            .line_height(c.ui_px(22.))
                            .child(
                                div()
                                    .mb_2()
                                    .text_color(rgb(c.accent))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("Terms and expressions"),
                            )
                            .child(terms.to_owned()),
                    );
                }
            }
        }
        div()
            .key_context("BookReader")
            .track_focus(&self.focus)
            .on_action(|_: &CloseWindow, w, _| w.remove_window())
            .on_action(|_: &crate::CloseTab, w, _| w.remove_window())
            .on_action(|action: &MenuAction, w, _| {
                if *action == MenuAction::Dismiss {
                    w.remove_window();
                }
            })
            .size_full()
            .flex()
            .flex_col()
            .font_family(self.interface_font.clone())
            .text_size(c.ui_px(13.))
            .bg(rgb(c.dialog))
            .text_color(rgb(c.dialog_text))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_5()
                    .py_3()
                    .border_b_1()
                    .border_color(rgb(c.border))
                    .child(
                        div()
                            .text_size(c.ui_px(17.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(self.language),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_right()
                            .text_color(rgb(c.muted))
                            .child(self.model.clone()),
                    ),
            )
            .child(body)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .justify_end()
                    .items_center()
                    .gap_2()
                    .px_4()
                    .py_2()
                    .border_t_1()
                    .border_color(rgb(c.border))
                    .child(button(
                        c,
                        "copy-translation",
                        "Copy translation",
                        copy.is_some(),
                        false,
                        move |_, _, cx| {
                            if let Some(text) = &copy {
                                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                            }
                        },
                    ))
                    .child(button(
                        c,
                        "close-translation",
                        "Done",
                        true,
                        true,
                        |_, w, _| w.remove_window(),
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keeps_glossary_out_of_copied_translation() {
        assert_eq!(
            split_translation("Индекс.\n\n<glossary>\nIndex — ключ."),
            ("Индекс.", "Index — ключ.")
        );
        assert_eq!(
            split_translation("Una sola frase."),
            ("Una sola frase.", "")
        );
    }
}
