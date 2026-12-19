use std::borrow::Cow;

use gpui::{AssetSource, SharedString, Styled, Svg, px, rgb, svg};

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if path == "welcome.png" {
            return Ok(Some(Cow::Borrowed(include_bytes!("../assets/welcome.png"))));
        }

        let shape = match path {
            "sidebar" => {
                r#"<rect x="2.5" y="4" width="19" height="16" rx="3"/><path d="M9 4v16M5.5 8h.5m-.5 4h.5"/>"#
            }
            "focus-mode" => r#"<path d="M3 9V4h5m8 0h5v5M3 15v5h5m8 0h5v-5M8 10h8m-8 4h8"/>"#,
            "trim" => r#"<path d="M6 3v15h15M3 6h15v15M10 10h4v4h-4z"/>"#,
            "history" => r#"<path d="M3 5v5h5M3 10a9 9 0 1 1 1 7M12 7v5l3 2"/>"#,
            "search" => r#"<circle cx="10.5" cy="10.5" r="7"/><path d="m16 16 5 5"/>"#,
            "folder" => {
                r#"<path d="M2 7V5a1 1 0 0 1 1-1h6l2 3h9a2 2 0 0 1 2 2v2M2 7v11a2 2 0 0 0 2 2h15l3-9H5l-2.5 8"/>"#
            }
            "book" => {
                r#"<path d="M12 6c-3-2-6-2-10-1v14c4-1 7-1 10 1 3-2 6-2 10-1V5c-4-1-7-1-10 1Zm0 0v14"/>"#
            }
            "file" => {
                r#"<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8Zm0 0v6h6M8 13h8m-8 4h6"/>"#
            }
            "settings" => {
                r#"<path d="M3 7h3m5 0h10M3 17h10m5 0h3"/><circle cx="8.5" cy="7" r="2.5"/><circle cx="15.5" cy="17" r="2.5"/>"#
            }
            "plus" => r#"<path d="M4 12h16M12 4v16"/>"#,
            "minus" => r#"<path d="M4 12h16"/>"#,
            "close" => r#"<path d="m6 6 12 12M6 18 18 6"/>"#,
            "left" => r#"<path d="m15 5-7 7 7 7"/>"#,
            "right" => r#"<path d="m9 5 7 7-7 7"/>"#,
            "down" => r#"<path d="m5 9 7 7 7-7"/>"#,
            "up" => r#"<path d="m5 15 7-7 7 7"/>"#,
            "check" => r#"<path d="m4 12 5 5L20 6"/>"#,
            _ => return Ok(None),
        };
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{shape}</svg>"#
        );
        Ok(Some(Cow::Owned(svg.into_bytes())))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

pub fn icon(name: &'static str, size: f32, color: u32) -> Svg {
    svg()
        .path(name)
        .size(px(size))
        .flex_none()
        .text_color(rgb(color))
}
