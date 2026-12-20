use crate::{epub_reader::decode_picture, text_book::TextBook};
use anyhow::{Context, Result, ensure};
use base64::prelude::*;
use gpui::SharedString;
use roxmltree::{Document, Node};
use std::collections::HashMap;

fn text(node: Node<'_, '_>) -> String {
    node.descendants()
        .filter(Node::is_text)
        .filter_map(|n| n.text())
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ")
}

fn href<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    node.attributes()
        .find(|a| a.name() == "href")?
        .value()
        .strip_prefix('#')
}

// Emit only known markup. The shared reflow layout handles typography and selection.
fn render(node: Node<'_, '_>, html: &mut String) {
    if node.is_text() {
        html.push_str(
            &node
                .text()
                .unwrap_or_default()
                .replace('&', "&amp;")
                .replace('<', "&lt;"),
        );
        return;
    }
    let tag = match node.tag_name().name() {
        "title" => "h2",
        "subtitle" => "h3",
        "p" if node.parent().is_some_and(|p| p.has_tag_name("title")) => "span",
        "v" | "text-author" => "p",
        "emphasis" => "em",
        "cite" | "epigraph" => "blockquote",
        "p" | "strong" | "code" | "table" | "tr" | "th" | "td" => node.tag_name().name(),
        "image" => {
            if let Some(id) = href(node) {
                html.push_str(&format!(
                    "<img src=\"{}\">",
                    id.replace('&', "&amp;")
                        .replace('"', "&quot;")
                        .replace('<', "&lt;")
                ));
            }
            return;
        }
        "empty-line" => {
            html.push_str("<br>");
            return;
        }
        _ => "",
    };
    if !tag.is_empty() {
        html.push_str(&format!("<{tag}>"));
    }
    for child in node.children() {
        render(child, html);
    }
    if !tag.is_empty() {
        html.push_str(&format!("</{tag}>"));
    }
    if tag == "span" {
        html.push(' ');
    }
}

impl TextBook {
    pub fn from_fb2(bytes: &[u8]) -> Result<(Self, Option<SharedString>, SharedString)> {
        let encoding = if let Some((enc, _)) = encoding_rs::Encoding::for_bom(bytes) {
            enc
        } else if bytes.starts_with(b"<?xml") {
            let header = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]);
            let declaration = header.split("?>").next().unwrap_or_default();
            if let Some((_, value)) = declaration.split_once("encoding") {
                let label = value
                    .split(['\'', '"'])
                    .nth(1)
                    .context("Invalid FB2 encoding.")?;
                encoding_rs::Encoding::for_label(label.as_bytes())
                    .context("Unsupported FB2 encoding.")?
            } else {
                encoding_rs::UTF_8
            }
        } else {
            encoding_rs::UTF_8
        };
        let (xml, _, errors) = encoding.decode(bytes);
        ensure!(!errors, "Invalid FB2 text encoding.");
        let doc = Document::parse(&xml).context("Could not read FB2 XML.")?;
        let root = doc.root_element();
        ensure!(
            root.has_tag_name("FictionBook"),
            "Expected a FictionBook document."
        );
        let info = root
            .children()
            .find(|n| n.has_tag_name("description"))
            .and_then(|d| d.children().find(|n| n.has_tag_name("title-info")));
        let fields = || info.into_iter().flat_map(|i| i.children());
        let title = fields()
            .find(|n| n.has_tag_name("book-title"))
            .map(text)
            .filter(|s| !s.is_empty())
            .map(Into::into);
        let authors = fields()
            .filter(|n| n.has_tag_name("author"))
            .map(|a| {
                let name = a
                    .children()
                    .filter(|n| {
                        matches!(
                            n.tag_name().name(),
                            "first-name" | "middle-name" | "last-name"
                        )
                    })
                    .map(text)
                    .collect::<Vec<_>>()
                    .join(" ");
                if name.is_empty() {
                    a.children()
                        .find(|n| n.has_tag_name("nickname"))
                        .map(text)
                        .unwrap_or_default()
                } else {
                    name
                }
            })
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        let mut book = Self {
            sections: vec![],
            cover: None,
            images: HashMap::new(),
        };
        for binary in root.children().filter(|n| n.has_tag_name("binary")) {
            if let Some(id) = binary.attribute("id")
                && let Ok(data) = BASE64_STANDARD.decode(text(binary).replace(' ', ""))
            {
                book.images.insert(id.to_owned(), data);
            }
        }
        book.cover = fields()
            .find(|n| n.has_tag_name("coverpage"))
            .and_then(|c| c.children().find_map(href))
            .and_then(|id| book.images.get(id))
            .and_then(|data| decode_picture(data, 128));
        for body in root.children().filter(|n| n.has_tag_name("body")) {
            book.collect_sections(body);
        }
        ensure!(
            !book.sections.is_empty(),
            "This FB2 has no readable sections."
        );
        Ok((book, title, authors.into()))
    }

    fn collect_sections(&mut self, parent: Node<'_, '_>) {
        let mut html = String::new();
        let mut label = parent
            .children()
            .find(|n| n.has_tag_name("title"))
            .map(text)
            .filter(|s| !s.is_empty());
        let mut flush = |book: &mut Self, html: &mut String| {
            if !html.is_empty() {
                let name = label
                    .take()
                    .unwrap_or_else(|| format!("Section {}", book.sections.len() + 1));
                book.sections.push((name.into(), std::mem::take(html)));
            }
        };
        for node in parent.children().filter(Node::is_element) {
            if node.has_tag_name("section") {
                flush(self, &mut html);
                self.collect_sections(node);
            } else {
                render(node, &mut html);
            }
        }
        flush(self, &mut html);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fb2_read_and_search() {
        let xml = r#"<FictionBook xmlns="urn:fb"><description><title-info><book-title>Лес</book-title><author><first-name>Анна</first-name><last-name>Иванова</last-name></author></title-info></description><body><section><title><p>Начало</p></title><p>А &amp; Б</p><section><title><p>Глава</p></title><p>Привет <emphasis>мир</emphasis></p></section></section></body></FictionBook>"#;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.FB2");
        std::fs::write(&path, xml).unwrap();
        let (source, title, author) = crate::document::Source::open(&path).unwrap();
        assert_eq!(title.as_ref(), "Лес");
        assert_eq!(author.as_ref(), "Анна Иванова");
        assert_eq!(source.len(), 2);
        assert_eq!(source.label(1).as_ref(), "Глава");
        assert_eq!(
            crate::search::Index::build(&source).find("Привет мир")[0].index,
            1
        );
    }
    #[test]
    fn fb2_legacy_encoding_and_embedded_image() {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(2, 2)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let data = BASE64_STANDARD.encode(png.into_inner());
        let xml = format!(
            r##"<?xml version="1.0" encoding="windows-1251"?>
        <FictionBook xmlns:l="http://www.w3.org/1999/xlink">
        <description><title-info><coverpage><image l:href="#pic"/></coverpage></title-info></description>
        <body><section><image l:href="#pic"/><p>Лес</p></section></body>
        <binary id="pic">{data}</binary></FictionBook>"##
        );
        let (bytes, _, _) = encoding_rs::WINDOWS_1251.encode(&xml);
        let (book, _, _) = TextBook::from_fb2(&bytes).unwrap();
        assert!(book.cover.is_some());
        for indexing in [true, false] {
            let blocks = book.blocks(0, indexing).unwrap();
            assert!(matches!(blocks[0], crate::document::Block::Picture(..)));
            assert_eq!(blocks[1].text(), Some("Лес"));
        }
    }

    #[test]
    fn fb2_bad_input() {
        for xml in [
            "<FictionBook>",
            "<other/>",
            "<FictionBook><body/></FictionBook>",
        ] {
            assert!(TextBook::from_fb2(xml.as_bytes()).is_err());
        }
    }
}
