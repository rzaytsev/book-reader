use crate::{
    document::{Block, Picture},
    epub_reader::{decode_picture, parse_blocks},
};
use anyhow::{Context, Result, ensure};
use gpui::SharedString;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, html};
use std::collections::HashMap;

#[derive(Default)]
pub struct TextBook {
    pub sections: Vec<(SharedString, String)>,
    pub cover: Option<Picture>,
    pub images: HashMap<String, Vec<u8>>,
}

impl TextBook {
    pub fn from_text(bytes: &[u8], markdown: bool) -> Result<Self> {
        let (input, _, errors) = encoding_rs::UTF_8.decode(bytes);
        ensure!(
            !errors && !input.contains('\0'),
            "Save the document as UTF-8 before opening it."
        );
        ensure!(!input.trim().is_empty(), "This document is empty.");
        let mut book = Self::default();
        if markdown {
            let parser = Parser::new_ext(&input, Options::ENABLE_TABLES);
            let mut events = Vec::new();
            let mut label = String::new();
            let mut heading = false;
            let mut depth = 0;
            for event in parser {
                match &event {
                    Event::Start(Tag::Heading { .. }) if depth == 0 => {
                        if !events.is_empty() {
                            book.markdown_section(&label, std::mem::take(&mut events));
                        }
                        label.clear();
                        heading = true;
                    }
                    Event::End(TagEnd::Heading(_)) => heading = false,
                    Event::Text(s) | Event::Code(s) if heading => label.push_str(s),
                    _ => {}
                }
                match event {
                    Event::Start(_) => depth += 1,
                    Event::End(_) => depth -= 1,
                    _ => {}
                }
                events.push(match event {
                    Event::Html(t) | Event::InlineHtml(t) => Event::Text(t),
                    e => e,
                });
            }
            if !events.is_empty() {
                book.markdown_section(&label, events);
            }
        } else {
            let mut section = String::new();
            for line in input.lines() {
                if section.len() >= 64000 && !line.trim().is_empty() {
                    book.push("", std::mem::take(&mut section));
                }
                if line.trim().is_empty() {
                    continue;
                }
                section.push_str("<p>");
                section.push_str(&line.replace('&', "&amp;").replace('<', "&lt;"));
                section.push_str("</p>");
            }
            if !section.is_empty() {
                book.push("", section);
            }
        }
        ensure!(!book.sections.is_empty(), "No readable text.");
        Ok(book)
    }

    fn markdown_section(&mut self, label: &str, events: Vec<Event<'_>>) {
        let mut body = String::new();
        html::push_html(&mut body, events.into_iter());
        self.push(label, body);
    }
    fn push(&mut self, label: &str, body: String) {
        let label = if label.trim().is_empty() {
            format!("Section {}", self.sections.len() + 1)
        } else {
            label.to_owned()
        };
        self.sections.push((label.into(), body));
    }
    pub fn blocks(&self, index: usize, text_only: bool) -> Result<Vec<Block>> {
        let html = &self.sections.get(index).context("Missing section.")?.1;
        let blocks = parse_blocks(html, |id| {
            let bytes = self.images.get(id)?;
            if text_only {
                Some(Picture::from_rgba(image::RgbaImage::new(1, 1)))
            } else {
                decode_picture(bytes, 1600)
            }
        });
        ensure!(!blocks.is_empty(), "This section has no readable content.");
        Ok(blocks)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn markdown_sections() {
        let book = TextBook::from_text(
            "# **One**\n\nHello\n\n## Two\n\nПривет *мир*\n\n```\n# code\n```".as_bytes(),
            true,
        )
        .unwrap();
        assert_eq!(book.sections.len(), 2);
        assert_eq!(book.sections[0].0.as_ref(), "One");
        assert_eq!(book.blocks(1, false).unwrap()[1].text(), Some("Привет мир"));
        let source = crate::document::Source::Text(book);
        assert_eq!(
            crate::search::Index::build(&source).find("Привет")[0].index,
            1
        );
    }
    #[test]
    fn literal_text() {
        let book = TextBook::from_text(b"<b> & *literal*\r\nnext", false).unwrap();
        let blocks = book.blocks(0, false).unwrap();
        assert_eq!(blocks[0].text(), Some("<b> & *literal*"));
        assert_eq!(blocks[1].text(), Some("next"));
        assert!(TextBook::from_text(b"  ", false).is_err());
    }
}
