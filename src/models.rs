use super::Connection;
use crate::icons::icon;
use gpui::{AnyElement, Context, Corner, anchored, deferred, div, point, prelude::*, px, rgb};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

type Model = (String, String);

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelPreferences {
    selected: Option<String>,
    translation: Option<String>,
    language: Option<String>,
    visible: Option<BTreeSet<String>>,
}

impl ModelPreferences {
    fn shown<'a>(&self, models: &'a [Model]) -> Vec<&'a Model> {
        let filtered: Vec<_> = models
            .iter()
            .filter(|(id, _)| self.visible.as_ref().is_none_or(|ids| ids.contains(id)))
            .collect();
        // Another account or a retired model can leave no saved choices available.
        if filtered.is_empty() {
            models.iter().collect()
        } else {
            filtered
        }
    }

    pub(super) fn current<'a>(&self, models: &'a [Model]) -> Option<&'a Model> {
        let shown = self.shown(models);
        shown
            .iter()
            .copied()
            .find(|(id, _)| Some(id) == self.selected.as_ref())
            .or_else(|| shown.first().copied())
    }

    pub(super) fn language(&self) -> &'static str {
        LANGUAGES
            .iter()
            .copied()
            .find(|&name| Some(name) == self.language.as_deref())
            .unwrap_or("Russian")
    }

    fn dedicated(&self, models: &[Model]) -> Option<usize> {
        models
            .iter()
            .position(|(id, _)| Some(id) == self.translation.as_ref())
    }

    pub(super) fn translator<'a>(&self, models: &'a [Model]) -> Option<&'a Model> {
        self.dedicated(models)
            .map(|i| &models[i])
            .or_else(|| self.current(models))
    }

    fn choose(&mut self, models: &[Model], field: Field, id: &str) {
        if field == Field::Language {
            if LANGUAGES.contains(&id) {
                self.language = Some(id.to_owned());
            }
            return;
        }
        if field == Field::Translation {
            self.translation = models.iter().find(|m| m.0 == id).map(|m| m.0.clone());
            return;
        }
        if !models.iter().any(|m| m.0 == id) {
            return;
        }
        let mut ids: BTreeSet<_> = self
            .shown(models)
            .into_iter()
            .map(|m| m.0.clone())
            .collect();
        if field == Field::Visible {
            if ids.contains(id) {
                if ids.len() == 1 {
                    return;
                }
                ids.remove(id);
            } else {
                ids.insert(id.to_owned());
            }
            self.visible = (ids.len() < models.len()).then_some(ids);
            self.selected = self.current(models).map(|m| m.0.clone());
        } else if ids.contains(id) {
            self.selected = Some(id.to_owned());
        }
    }
}

const LANGUAGES: &[&str] = &[
    "English",
    "Russian",
    "Spanish",
    "Arabic",
    "Bengali",
    "Bulgarian",
    "Catalan",
    "Chinese (Simplified)",
    "Chinese (Traditional)",
    "Czech",
    "Danish",
    "Dutch",
    "Estonian",
    "Finnish",
    "French",
    "German",
    "Greek",
    "Hebrew",
    "Hindi",
    "Hungarian",
    "Indonesian",
    "Italian",
    "Japanese",
    "Korean",
    "Latvian",
    "Lithuanian",
    "Norwegian",
    "Persian",
    "Polish",
    "Portuguese",
    "Romanian",
    "Serbian",
    "Slovak",
    "Swedish",
    "Thai",
    "Turkish",
    "Ukrainian",
    "Vietnamese",
];

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Field {
    Chat,
    Visible,
    Translation,
    Language,
}

impl Connection {
    fn select_model(&mut self, field: Field, id: &str, cx: &mut Context<Self>) {
        let Some(login) = &self.login else { return };
        let saved = self.reader.update(cx, |reader, cx| {
            let mut next = reader.settings.clone();
            next.models.choose(&login.models, field, id);
            reader.storage.save_settings(&next)?;
            self.preferences = next.models.clone();
            reader.settings = next;
            cx.notify();
            Ok::<_, anyhow::Error>(())
        });
        if field != Field::Visible {
            self.popup = None;
        }
        self.problem =
            (!matches!(saved, Ok(Ok(())))).then(|| "Could not save your model preferences.".into());
        cx.notify();
    }

    pub(super) fn model_dropdown(
        &self,
        field: Field,
        models: &[Model],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let prefs = &self.preferences;
        let shown = prefs.shown(models);
        let checklist = field == Field::Visible;
        let current = prefs.current(models);
        let dedicated = prefs.dedicated(models);
        let follow = "Same as chat";
        let (label, value) = match field {
            Field::Chat => ("Model", current.map(|m| m.1.clone()).unwrap_or_default()),
            Field::Visible => (
                "Models in chat",
                format!("{} of {} shown", shown.len(), models.len()),
            ),
            Field::Translation => (
                "Translation model",
                dedicated
                    .map(|i| models[i].1.as_str())
                    .unwrap_or(follow)
                    .to_owned(),
            ),
            Field::Language => ("Translate to", prefs.language().to_owned()),
        };
        let c = self.colors;
        let open = self
            .popup
            .as_ref()
            .is_some_and(|(active, _)| *active == field);
        let trigger = div()
            .id(label)
            .relative()
            .flex_none()
            .h(px(32.))
            .w_full()
            .rounded_md()
            .border_1()
            .border_color(rgb(if open { c.accent } else { c.border }))
            .bg(rgb(if open { c.active } else { c.panel }))
            .hover(move |el| el.bg(rgb(c.hover)))
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .cursor_pointer()
            .child(label)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_right()
                    .text_color(rgb(c.dialog_text))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(value),
            )
            .child(icon(if open { "up" } else { "down" }, 14., c.accent));
        if !open {
            return trigger
                .on_click(cx.listener(move |s, _, window, cx| {
                    let owner = window.window_handle().window_id();
                    let weak = cx.weak_entity();
                    let dismiss = cx.intercept_keystrokes(move |event, w, cx| {
                        if w.window_handle().window_id() == owner {
                            if event.keystroke.key == "escape" {
                                cx.stop_propagation();
                            }
                            weak.update(cx, |s, cx| {
                                s.popup = None;
                                cx.notify();
                            })
                            .ok();
                        }
                    });
                    s.popup = Some((field, dismiss));
                    cx.notify();
                }))
                .into_any_element();
        }

        let mut menu = div()
            .id("model-list")
            .occlude()
            .w(px(288.))
            .p_1()
            .border_1()
            .border_color(rgb(c.border))
            .rounded_lg()
            .bg(rgb(c.dialog))
            .shadow_lg()
            .text_color(rgb(c.dialog_text))
            .text_size(c.ui_px(13.))
            .on_mouse_down_out(cx.listener(|s, _, _, cx| {
                s.popup = None;
                cx.notify();
            }));
        let mut rows = div()
            .id("model-options")
            .overflow_y_scroll()
            .max_h(px(224.));
        let mut options = Vec::new();
        if field == Field::Language {
            options.extend(
                LANGUAGES
                    .iter()
                    .map(|&name| (name, name, name == prefs.language())),
            );
        } else {
            if field == Field::Translation {
                options.push(("", follow, dedicated.is_none()));
            }
            for (index, model) in models.iter().enumerate() {
                let visible = shown.contains(&model);
                if field == Field::Chat && !visible {
                    continue;
                }
                let checked = match field {
                    Field::Visible => visible,
                    Field::Translation => dedicated == Some(index),
                    _ => current == Some(model),
                };
                options.push((model.0.as_str(), model.1.as_str(), checked));
            }
        }
        for (index, (id, name, checked)) in options.into_iter().enumerate() {
            let locked = checklist && checked && shown.len() == 1;
            let mark = div()
                .size(px(16.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .when(checklist, |el| {
                    el.border_1()
                        .rounded_sm()
                        .border_color(rgb(if checked { c.primary } else { c.border }))
                        .when(checked, |el| el.bg(rgb(c.primary)))
                })
                .when(checked, |el| {
                    el.child(icon(
                        "check",
                        13.,
                        if checklist { c.primary_text } else { c.accent },
                    ))
                });
            let id = id.to_owned();
            rows = rows.child(
                div()
                    .id(("model-choice", index))
                    .h(px(32.))
                    .px_2()
                    .rounded_md()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(mark)
                    .child(div().flex_1().min_w_0().truncate().child(name.to_owned()))
                    .when(!checklist && checked, |el| {
                        el.bg(rgb(c.active)).text_color(rgb(c.accent))
                    })
                    .when(locked, |el| el.text_color(rgb(c.muted)))
                    .when(!locked, |el| {
                        el.cursor_pointer()
                            .hover(move |el| el.bg(rgb(c.hover)))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.select_model(field, &id, cx);
                            }))
                    }),
            );
        }
        menu = menu.child(rows);
        if checklist {
            menu = menu.child(
                div()
                    .px_2()
                    .py_1()
                    .border_t_1()
                    .border_color(rgb(c.border))
                    .text_size(c.ui_px(11.))
                    .text_color(rgb(c.muted))
                    .child("Keep at least one model checked."),
            );
        }
        // The trigger is a centered flex row. Anchor the popup at its top edge.
        trigger
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size(px(0.))
                    .child(deferred(
                        anchored()
                            .anchor(Corner::BottomLeft)
                            .offset(point(px(0.), px(-4.)))
                            .snap_to_window_with_margin(px(8.))
                            .child(menu),
                    )),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn models() -> Vec<Model> {
        vec![
            ("a".into(), "One".into()),
            ("b".into(), "Two".into()),
            ("c".into(), "Three".into()),
        ]
    }

    #[test]
    fn preferences_round_trip_by_id_and_translation_can_use_a_hidden_model() {
        let mut list = models();
        let mut prefs = ModelPreferences::default();
        assert_eq!(prefs.shown(&list).len(), 3);
        prefs.choose(&list, Field::Chat, "b");
        prefs.choose(&list, Field::Translation, "c");
        prefs.choose(&list, Field::Language, "Spanish");
        prefs.choose(&list, Field::Visible, "c");
        list.reverse();
        let stored = serde_json::to_string(&prefs).unwrap();
        let mut restored: ModelPreferences = serde_json::from_str(&stored).unwrap();
        assert_eq!(restored.language(), "Spanish");
        assert_eq!(restored.shown(&list).len(), 2);
        assert_eq!(restored.current(&list).unwrap().0, "b");
        assert_eq!(restored.translator(&list).unwrap().0, "c");
        restored.choose(&list, Field::Translation, "");
        assert_eq!(restored.translator(&list), restored.current(&list));
    }

    #[test]
    fn keeps_an_available_model_and_handles_an_account_change() {
        let list = models();
        let mut prefs = ModelPreferences::default();
        for id in ["a", "b", "c"] {
            prefs.choose(&list, Field::Visible, id);
        }
        assert_eq!(prefs.shown(&list), vec![&list[2]]);
        assert_eq!(prefs.current(&list).unwrap().0, "c");
        assert_eq!(prefs.current(&list[..1]).unwrap().0, "a");
        assert_eq!(prefs.current(&[]), None);
        prefs.choose(&list, Field::Visible, "a");
        prefs.choose(&list, Field::Visible, "b");
        assert!(prefs.visible.is_none());
    }
}
