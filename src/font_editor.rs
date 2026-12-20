use super::Preferences;
use crate::{
    icons::icon,
    settings::{
        BOOK_FONT, BOOK_RANGE, BOOK_SIZE, CODE_FONT, CODE_RANGE, CODE_SIZE, SPACING, SPACING_RANGE,
        Settings, UI_FONT, UI_RANGE, UI_SIZE,
    },
    view::button,
};
use gpui::{
    Context, Keystroke, ScrollStrategy, SharedString, UniformListScrollHandle, div, prelude::*, px,
    rgb, uniform_list,
};

#[derive(Default, Clone, Copy, PartialEq)]
enum Target {
    #[default]
    Books,
    Interface,
    Code,
}

impl Target {
    fn family(self, settings: &Settings) -> &SharedString {
        match self {
            Self::Books => &settings.book_font,
            Self::Interface => &settings.interface_font,
            Self::Code => &settings.code_font,
        }
    }

    fn default_family(self) -> &'static str {
        match self {
            Self::Books => BOOK_FONT,
            Self::Interface => UI_FONT,
            Self::Code => CODE_FONT,
        }
    }
}

fn label(family: &str) -> &str {
    if family == UI_FONT {
        "System font"
    } else {
        family
    }
}

#[derive(Default)]
pub(super) struct FontPicker {
    target: Target,
    names: Vec<SharedString>,
    query: String,
    matches: Vec<SharedString>,
    scroll: UniformListScrollHandle,
}

impl FontPicker {
    pub(super) fn open(&mut self) {
        if self.names.is_empty() {
            // GPUI also lists fallback fonts from other platforms.
            let mut names = core_text::font_manager::copy_available_font_family_names()
                .iter()
                .map(|name| name.to_string())
                .collect::<Vec<_>>();
            names.retain(|name| !name.starts_with('.') && !name.trim().is_empty());
            names.sort_by_cached_key(|name| name.to_lowercase());
            self.names.push(UI_FONT.into());
            self.names.extend(names.into_iter().map(SharedString::from));
        }
        self.clear();
    }

    fn clear(&mut self) {
        self.query.clear();
        self.filter();
    }

    fn filter(&mut self) {
        let query = self.query.to_lowercase();
        self.matches = self
            .names
            .iter()
            .filter(|name| label(name).to_lowercase().contains(query.trim()))
            .cloned()
            .collect();
        if !self.matches.is_empty() {
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
    }

    pub(super) fn captures(&self, k: &Keystroke) -> bool {
        if k.modifiers.platform {
            return k.key == "v";
        }
        !k.modifiers.control
            && (k.key.chars().count() == 1
                || matches!(k.key.as_str(), "space" | "escape" | "backspace" | "enter"))
    }
}

#[derive(Clone, Copy)]
enum Measure {
    Size(Target),
    Spacing,
}

impl Measure {
    fn value(self, s: &Settings) -> u8 {
        match self {
            Self::Size(Target::Books) => s.book_font_size,
            Self::Size(Target::Interface) => s.interface_font_size,
            Self::Size(Target::Code) => s.code_font_size,
            Self::Spacing => (s.book_line_spacing * 10.).round() as u8,
        }
    }

    fn set(self, s: &mut Settings, value: u8) {
        match self {
            Self::Size(Target::Books) => s.book_font_size = value,
            Self::Size(Target::Interface) => s.interface_font_size = value,
            Self::Size(Target::Code) => s.code_font_size = value,
            Self::Spacing => s.book_line_spacing = f32::from(value) / 10.,
        }
    }
}

impl Preferences {
    fn stepper(&self, measure: Measure, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = self.settings.theme.colors();
        let value = measure.value(&self.settings);
        let (range, default) = match measure {
            Measure::Size(Target::Books) => (BOOK_RANGE, BOOK_SIZE),
            Measure::Size(Target::Code) => (CODE_RANGE, CODE_SIZE),
            Measure::Size(Target::Interface) => (UI_RANGE, UI_SIZE),
            Measure::Spacing => (SPACING_RANGE, SPACING),
        };
        let (name, display, ids) = match measure {
            Measure::Size(_) => (
                "Size",
                format!("{value} px"),
                ["size-down", "size-default", "size-up"],
            ),
            Measure::Spacing => (
                "Line spacing",
                format!("{:.1}×", f32::from(value) / 10.),
                ["spacing-down", "spacing-default", "spacing-up"],
            ),
        };
        let change = |next| cx.listener(move |p, _, _, cx| p.apply(|s| measure.set(s, next), cx));
        div()
            .flex()
            .gap_1()
            .items_center()
            .child(div().mr_1().child(name))
            .child(button(
                c,
                ids[0],
                "−",
                value > *range.start(),
                false,
                change(value - 1),
            ))
            .child(button(c, ids[1], display, value != default, false, change(default)).w(px(60.)))
            .child(button(
                c,
                ids[2],
                "+",
                value < *range.end(),
                false,
                change(value + 1),
            ))
    }

    fn choose_font(&mut self, family: SharedString, cx: &mut Context<Self>) {
        let target = self.fonts.target;
        self.apply(
            move |s| match target {
                Target::Books => s.book_font = family,
                Target::Code => s.code_font = family,
                Target::Interface => s.interface_font = family,
            },
            cx,
        );
    }

    pub(super) fn filter_fonts(&mut self, k: &Keystroke, cx: &mut Context<Self>) {
        match k.key.as_str() {
            "enter" => {
                if let Some(name) = self.fonts.matches.first().cloned() {
                    self.choose_font(name, cx);
                }
                return;
            }
            "escape" => self.fonts.query.clear(),
            "backspace" => {
                self.fonts.query.pop();
            }
            "space" => self.fonts.query.push(' '),
            "v" if k.modifiers.platform => {
                if let Some(text) = cx.read_from_clipboard().and_then(|clip| clip.text()) {
                    self.fonts.query = text.trim().chars().take(100).collect();
                }
            }
            _ if self.fonts.query.len() < 100 => self
                .fonts
                .query
                .push_str(k.key_char.as_deref().unwrap_or(&k.key)),
            _ => return,
        }
        self.fonts.filter();
        cx.notify();
    }

    pub(super) fn font_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.settings.theme.colors();
        let target = self.fonts.target;
        let current = target.family(&self.settings).clone();
        let query = &self.fonts.query;
        let count = self.fonts.matches.len();
        let size = Measure::Size(target);
        let preview_size = f32::from(size.value(&self.settings));
        let sample = match target {
            Target::Books => "The sky grew lighter.\nThe hills came into view.",
            Target::Interface => "Contents    Library    Notebook    100%",
            Target::Code => "let pages = 42;  // 0O 1lI",
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p_4()
            .gap_3()
            .font_family(UI_FONT)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .children(
                        [
                            ("Books", Target::Books),
                            ("Interface", Target::Interface),
                            ("Code", Target::Code),
                        ]
                        .map(|(name, kind)| {
                            button(
                                c,
                                name,
                                name,
                                true,
                                target == kind,
                                cx.listener(move |p, _, _, cx| {
                                    p.fonts.target = kind;
                                    p.fonts.clear();
                                    p.error = None;
                                    cx.notify();
                                }),
                            )
                        }),
                    )
                    .child(div().flex_1())
                    .child(button(
                        c,
                        "default-font",
                        "Reset font",
                        current.as_ref() != target.default_family(),
                        false,
                        cx.listener(move |p, _, _, cx| {
                            p.choose_font(target.default_family().into(), cx);
                            p.fonts.clear();
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .flex_none()
                    .child(self.stepper(size, cx))
                    .when(target == Target::Books, |row| {
                        row.child(self.stepper(Measure::Spacing, cx))
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .bg(rgb(c.panel))
                    .rounded_lg()
                    .p_4()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(label(&current).to_owned()),
                            )
                            .child(div().flex_1())
                            .when(target == Target::Books, |d| {
                                d.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(rgb(c.muted))
                                        .child("Reflowable books"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .font_family(current.clone())
                            .text_size(px(preview_size))
                            .line_height(px(preview_size
                                * if target == Target::Books {
                                    self.settings.book_line_spacing
                                } else {
                                    1.6
                                }))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .child(sample),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .border_b_1()
                    .border_color(rgb(c.border))
                    .pb_2()
                    .child(icon("search", 16., c.muted))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_color(rgb(if query.is_empty() { c.muted } else { c.ink }))
                            .child(if query.is_empty() {
                                "Type to filter fonts…".to_string()
                            } else {
                                query.clone()
                            }),
                    )
                    .when(!query.is_empty(), |d| {
                        d.child(
                            button(
                                c,
                                "clear-filter",
                                "Clear",
                                true,
                                false,
                                cx.listener(|p, _, _, cx| {
                                    p.fonts.clear();
                                    cx.notify();
                                }),
                            )
                            .h(px(22.)),
                        )
                    })
                    .child(div().text_color(rgb(c.muted)).child(count.to_string())),
            )
            .when(count == 0, |d| {
                d.child(
                    div()
                        .p_3()
                        .child("No matching fonts. Press Escape to clear the filter."),
                )
            })
            .when(count > 0, |d| {
                d.child(
                    uniform_list(
                        "font-list",
                        count,
                        cx.processor(move |p, range: std::ops::Range<usize>, _, cx| {
                            range
                                .map(|index| {
                                    let name = p.fonts.matches[index].clone();
                                    let active = name == current;
                                    div().h(px(39.)).child(
                                        div()
                                            .id(("font", index))
                                            .rounded_md()
                                            .h(px(37.))
                                            .px_3()
                                            .items_center()
                                            .flex()
                                            .gap_2()
                                            .cursor_pointer()
                                            .when(active, |row| {
                                                row.bg(rgb(c.active)).text_color(rgb(c.accent))
                                            })
                                            .hover(move |row| row.bg(rgb(c.hover)))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .child(label(&name).to_string()),
                                            )
                                            .child(
                                                div()
                                                    .font_family(name.clone())
                                                    .text_size(px(17.))
                                                    .child("Aa 123"),
                                            )
                                            .child(div().w(px(16.)).when(active, |d| {
                                                d.child(icon("check", 15., c.accent))
                                            }))
                                            .on_click(cx.listener(move |p, _, _, cx| {
                                                p.choose_font(name.clone(), cx)
                                            })),
                                    )
                                })
                                .collect()
                        }),
                    )
                    .track_scroll(self.fonts.scroll.clone())
                    .min_h_0()
                    .flex_1(),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_family_names_and_system_label() {
        let mut picker = FontPicker {
            names: vec![UI_FONT.into(), "Avenir Next".into(), "Georgia".into()],
            ..Default::default()
        };
        picker.query = "VENIR n".into();
        picker.filter();
        assert_eq!(picker.matches[0].as_ref(), "Avenir Next");
        picker.query = "system".into();
        picker.filter();
        assert_eq!(picker.matches[0].as_ref(), UI_FONT);
        picker.clear();
        assert_eq!(picker.matches.len(), 3);
    }
}
