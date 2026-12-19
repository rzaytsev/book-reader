use super::Preferences;
use crate::{
    settings::{COLOR_ROLES, Colors, Settings, Theme, parse_color},
    view::button,
};
use gpui::{
    Bounds, ClipboardItem, Context, Keystroke, MouseButton, Pixels, canvas, div, linear_color_stop,
    linear_gradient, prelude::*, px, relative, rgb,
};
use std::{cell::Cell, rc::Rc};

#[derive(Default)]
pub(super) struct Editor {
    selected: usize,
    hex: String,
    editing: bool,
    select_all: bool,
    drag: Option<(u32, Bounds<Pixels>)>,
}

impl Editor {
    pub(super) fn load(&mut self, settings: &Settings) {
        let color = (COLOR_ROLES[self.selected].get)(&settings.colors());
        self.set(color);
        self.drag = None;
    }

    fn set(&mut self, color: u32) {
        self.hex = format!("{color:06X}");
        self.editing = false;
        self.select_all = false;
    }

    pub(super) fn captures(&self, k: &Keystroke) -> bool {
        self.editing
            && if k.modifiers.platform {
                matches!(k.key.as_str(), "v" | "a" | "c")
            } else {
                !k.modifiers.control
                    && !k.modifiers.alt
                    && (k.key.len() == 1
                        || matches!(k.key.as_str(), "enter" | "escape" | "backspace" | "delete"))
            }
    }

    fn slide(&mut self, x: Pixels, fallback: u32) {
        if let Some((shift, bounds)) = self.drag {
            let percent =
                (f32::from(x - bounds.left()) / f32::from(bounds.size.width)).clamp(0., 1.);
            let channel = (percent * 255.).round() as u32;
            let old = parse_color(&self.hex).unwrap_or(fallback);
            self.set((old & !(255 << shift)) | (channel << shift));
        }
    }
}

impl Preferences {
    fn save_color(&mut self, cx: &mut Context<Self>) {
        let Some(color) = parse_color(&self.editor.hex) else {
            self.error = Some("Enter six hex digits, for example #286A57.".into());
            cx.notify();
            return;
        };
        let role = &COLOR_ROLES[self.editor.selected];
        self.apply(
            |s| {
                s.theme_colors
                    .entry(s.theme)
                    .or_default()
                    .insert(role.key.into(), format!("#{color:06X}"));
            },
            cx,
        );
        if self.error.is_none() {
            self.editor.load(&self.settings);
        }
    }

    pub(super) fn edit_hex(&mut self, k: &Keystroke, cx: &mut Context<Self>) {
        self.error = None;
        let editor = &mut self.editor;
        match (k.modifiers.platform, k.key.as_str()) {
            (true, "a") => editor.select_all = true,
            (true, "c") => {
                cx.write_to_clipboard(ClipboardItem::new_string(format!("#{}", editor.hex)))
            }
            (true, "v") => {
                if let Some(value) = cx
                    .read_from_clipboard()
                    .and_then(|clip| clip.text())
                    .and_then(|v| parse_color(&v))
                {
                    editor.hex = format!("{value:06X}");
                    editor.select_all = true;
                } else {
                    self.error = Some("Paste a color in #RRGGBB format.".into());
                }
            }
            (_, "escape") => editor.load(&self.settings),
            (_, "enter") => return self.save_color(cx),
            (_, key) => {
                let digit = key.len() == 1 && key.as_bytes()[0].is_ascii_hexdigit();
                if !digit && !matches!(key, "backspace" | "delete") {
                    return;
                }
                if editor.select_all {
                    editor.hex.clear();
                }
                editor.select_all = false;
                if !digit {
                    editor.hex.pop();
                } else if editor.hex.len() < 6 {
                    editor.hex.push_str(&key.to_ascii_uppercase());
                }
            }
        }
        cx.notify();
    }

    fn channel(
        &self,
        label: &'static str,
        shift: u32,
        color: u32,
        c: Colors,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let bounds = Rc::new(Cell::new(None));
        let target = bounds.clone();
        let level = (color >> shift) & 255;
        let low = color & !(255 << shift);
        let high = color | (255 << shift);
        div()
            .flex()
            .gap_3()
            .items_center()
            .h(px(26.))
            .child(div().w(px(14.)).text_color(rgb(c.muted)).child(label))
            .child(
                div()
                    .id(label)
                    .relative()
                    .flex_1()
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |p, event: &gpui::MouseDownEvent, _, cx| {
                            p.editor.drag = target.get().map(|b| (shift, b));
                            p.editor.slide(event.position.x, color);
                            p.error = None;
                            cx.notify();
                        }),
                    )
                    .child(
                        canvas(move |b, _, _| bounds.set(Some(b)), |_, (), _, _| {})
                            .absolute()
                            .inset_0(),
                    )
                    .child(div().w_full().h(px(10.)).rounded_full().bg(linear_gradient(
                        90.,
                        linear_color_stop(rgb(low), 0.),
                        linear_color_stop(rgb(high), 1.),
                    )))
                    .child(
                        div()
                            .absolute()
                            .left(relative(level as f32 / 255.))
                            .ml(px(-7.))
                            .size(px(14.))
                            .rounded_full()
                            .border_2()
                            .border_color(rgb(c.ink))
                            .bg(rgb(color))
                            .shadow_sm(),
                    ),
            )
            .child(
                div()
                    .w(px(28.))
                    .font_family("Menlo")
                    .text_size(px(12.))
                    .child(format!("{level:3}")),
            )
    }

    pub(super) fn color_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.settings.theme;
        let c = theme.colors();
        let palette = self.settings.colors();
        let overrides = self.settings.theme_colors.get(&theme);
        let selected = self.editor.selected;
        let role = &COLOR_ROLES[selected];
        let saved = (role.get)(&palette);
        let draft = parse_color(&self.editor.hex);
        let color = draft.unwrap_or(saved);
        let custom = |key: &str| overrides.is_some_and(|m| m.contains_key(key));
        let overridden = custom(role.key);
        let mut list = div()
            .id("color-roles")
            .flex_none()
            .w(relative(0.42))
            .h_full()
            .overflow_y_scroll()
            .bg(rgb(c.panel))
            .border_r_1()
            .border_color(rgb(c.border))
            .px_2()
            .pb_3();
        let mut group = "";
        for (index, item) in COLOR_ROLES.iter().enumerate() {
            if item.group != group {
                group = item.group;
                list = list.child(
                    div()
                        .px_2()
                        .pt_4()
                        .pb_2()
                        .text_size(px(11.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(c.muted))
                        .child(group.to_uppercase()),
                );
            }
            list = list.child(
                div()
                    .id(("color", index))
                    .rounded_md()
                    .h(px(33.))
                    .flex()
                    .items_center()
                    .px_2()
                    .gap_2()
                    .cursor_pointer()
                    .when(index == selected, |d| {
                        d.bg(rgb(c.active))
                            .text_color(rgb(c.accent))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                    })
                    .hover(move |d| d.bg(rgb(c.hover)))
                    .on_click(cx.listener(move |p, _, _, cx| {
                        p.editor.selected = index;
                        p.editor.load(&p.settings);
                        p.error = None;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex_none()
                            .size(px(18.))
                            .rounded_sm()
                            .bg(rgb((item.get)(&palette)))
                            .border_1()
                            .border_color(rgb(c.border)),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(item.label))
                    .when(custom(item.key), |d| {
                        d.child(div().size(px(6.)).rounded_full().bg(rgb(c.accent)))
                    }),
            );
        }
        let editing = self.editor.editing;
        let editor = div()
            .id("color-detail")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .child(
                div()
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(17.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(role.label),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .children([("Saved", saved), ("New", color)].map(|(label, value)| {
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .h(px(68.))
                                            .rounded_md()
                                            .bg(rgb(value))
                                            .border_1()
                                            .border_color(rgb(c.border)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(rgb(c.muted))
                                            .child(label),
                                    )
                            })),
                    )
                    .child(
                        div().flex().items_center().gap_3().child("Hex").child(
                            div()
                                .id("hex")
                                .cursor_text()
                                .flex_1()
                                .rounded_md()
                                .border_1()
                                .border_color(rgb(if editing { c.accent } else { c.border }))
                                .p_2()
                                .font_family("Menlo")
                                .on_click(cx.listener(|p, _, _, cx| {
                                    p.editor.editing = true;
                                    p.editor.select_all = true;
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .child("#")
                                        .child(
                                            div()
                                                .when(editing && self.editor.select_all, |d| {
                                                    d.bg(rgb(c.selection))
                                                })
                                                .child(self.editor.hex.clone()),
                                        )
                                        .when(editing && !self.editor.select_all, |d| {
                                            d.child(div().w(px(1.)).bg(rgb(c.accent)))
                                        }),
                                ),
                        ),
                    )
                    .child(self.channel("R", 16, color, c, cx))
                    .child(self.channel("G", 8, color, c, cx))
                    .child(self.channel("B", 0, color, c, cx))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(button(
                                c,
                                "reset-color",
                                "Reset color",
                                overridden || draft != Some(saved),
                                false,
                                cx.listener(move |p, _, _, cx| {
                                    if overridden {
                                        p.apply(|s| s.reset_color(role.key), cx);
                                    } else {
                                        p.error = None;
                                    }
                                    p.editor.load(&p.settings);
                                    cx.notify();
                                }),
                            ))
                            .child(
                                button(
                                    Colors {
                                        hover: c.primary,
                                        ..c
                                    },
                                    "apply-color",
                                    "Apply",
                                    draft.is_some() && draft != Some(saved),
                                    false,
                                    cx.listener(|p, _, _, cx| p.save_color(cx)),
                                )
                                .bg(rgb(c.primary))
                                .text_color(rgb(c.primary_text))
                                .px_4()
                                .when(draft.is_none() || draft == Some(saved), |d| d.opacity(0.45)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(c.muted))
                            .child("Apply saves to settings.json. A dot marks each override."),
                    ),
            );
        div()
            .font_family(crate::settings::UI_FONT)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .on_mouse_move(cx.listener(move |p, event: &gpui::MouseMoveEvent, _, cx| {
                if event.pressed_button != Some(MouseButton::Left) {
                    p.editor.drag = None;
                }
                if p.editor.drag.is_some() {
                    p.editor.slide(event.position.x, color);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|p, _, _, _| p.editor.drag = None),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|p, _, _, _| p.editor.drag = None),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .px_3()
                    .py_2()
                    .gap_1()
                    .border_b_1()
                    .border_color(rgb(c.border))
                    .children(Theme::ALL.map(|t| {
                        button(
                            c,
                            t.label(),
                            t.label(),
                            true,
                            t == theme,
                            cx.listener(move |p, _, _, cx| {
                                p.apply(|s| s.theme = t, cx);
                                p.editor.load(&p.settings);
                            }),
                        )
                    }))
                    .child(div().flex_1())
                    .child(button(
                        c,
                        "reset-theme",
                        "Reset theme",
                        overrides.is_some_and(|m| !m.is_empty()),
                        false,
                        cx.listener(move |p, _, _, cx| {
                            p.apply(
                                |s| {
                                    s.theme_colors.remove(&theme);
                                },
                                cx,
                            );
                            p.editor.load(&p.settings);
                        }),
                    )),
            )
            .child(div().flex().flex_1().min_h_0().child(list).child(editor))
    }
}
