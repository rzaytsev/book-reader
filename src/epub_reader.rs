use std::{
    borrow::Cow,
    collections::HashMap,
    fs::File,
    io::{BufReader, Cursor},
    ops::Range,
    path::{Component, Path, PathBuf},
    sync::Mutex,
};

use anyhow::{Context as _, Result, anyhow, ensure};
use epub::doc::{EpubDoc, NavPoint};
use gpui::SharedString;
use image::{ImageReader, Limits};
use percent_encoding::percent_decode_str;
use scraper::{ElementRef, Html, Node, Selector};

use crate::document::{Block, Emphasis, ListPlacement, Picture, Table, TableCell, TextKind};

type Archive = EpubDoc<BufReader<File>>;

pub struct Epub {
    archive: Mutex<Archive>,
    pub cover: Option<Picture>,
    chapters: Vec<(PathBuf, SharedString)>,
}

impl Epub {
    pub fn open(path: &Path) -> Result<(Self, Option<SharedString>, Option<SharedString>)> {
        let mut archive = EpubDoc::new(path).context("Could not read this EPUB.")?;
        let title = archive.get_title().and_then(metadata_text);
        let author = archive
            .mdata("creator")
            .and_then(|item| metadata_text(item.value.clone()));

        let mut labels = HashMap::new();
        if let Some((nav_path, html)) = archive.get_nav_id().and_then(|id| {
            Some((
                archive.resources.get(&id)?.path.clone(),
                archive.get_resource(&id)?.0,
            ))
        }) {
            let navigation = Html::parse_document(&decode(&html));
            let nav = Selector::parse("nav").expect("valid nav selector");
            let links = Selector::parse("a[href]").expect("valid link selector");
            let mut sections = navigation.select(&nav);
            if let Some(section) = sections.find(|element| {
                element
                    .attr("epub:type")
                    .is_some_and(|value| value.split_ascii_whitespace().any(|token| token == "toc"))
                    || element.attr("role") == Some("doc-toc")
            }) {
                for link in section.select(&links) {
                    if let Some(path) = link
                        .attr("href")
                        .and_then(|href| member_path(&nav_path, href))
                    {
                        add_label(&mut labels, &path, &link.text().collect::<String>());
                    }
                }
            }
        }
        ncx_labels(&archive.toc, &mut labels);

        let chapters: Vec<_> = archive
            .spine
            .iter()
            .filter_map(|entry| archive.resources.get(&entry.idref))
            .enumerate()
            .map(|(index, resource)| {
                let label = matching_path(&resource.path)
                    .and_then(|key| labels.get(&key))
                    .cloned()
                    .unwrap_or_else(|| format!("Section {}", index + 1).into());
                (resource.path.clone(), label)
            })
            .collect();
        ensure!(!chapters.is_empty(), "This EPUB has no readable sections.");
        Ok((
            Self {
                cover: archive
                    .get_cover()
                    .and_then(|(bytes, _)| decode_picture(&bytes, 128)),
                archive: Mutex::new(archive),
                chapters,
            },
            title,
            author,
        ))
    }

    pub fn len(&self) -> usize {
        self.chapters.len()
    }

    pub fn label(&self, index: usize) -> SharedString {
        self.chapters[index].1.clone()
    }

    pub fn load(&self, index: usize) -> Result<Vec<Block>> {
        self.blocks(index, false)
    }

    pub fn blocks(&self, index: usize, text_only: bool) -> Result<Vec<Block>> {
        let path = &self.chapters.get(index).context("Section is missing.")?.0;
        let mut archive = self
            .archive
            .lock()
            .map_err(|_| anyhow!("Could not read this EPUB."))?;
        let bytes = archive
            .get_resource_by_path(path)
            .context("This section is missing.")?;
        if archive
            .get_resource_mime_by_path(path)
            .is_some_and(|mime| mime.starts_with("image/") && mime != "image/svg+xml")
        {
            if text_only {
                return Ok(Vec::new());
            }
            return Ok(vec![Block::Picture(
                decode_picture(&bytes, 1600).context("Could not display this picture.")?,
                None,
            )]);
        }

        // Preserve image slots so indexed text offsets match the displayed section.
        let placeholder = text_only.then(|| Picture::from_rgba(image::RgbaImage::new(1, 1)));
        let blocks = parse_blocks(&decode(&bytes), |href| {
            if text_only {
                return placeholder.clone();
            }
            let path = member_path(path, href)?;
            let bytes = archive.get_resource_by_path(path)?;
            decode_picture(&bytes, 1600)
        });
        ensure!(!blocks.is_empty(), "This section has no readable content.");
        Ok(blocks)
    }
}

fn metadata_text(value: String) -> Option<SharedString> {
    let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
    (!value.is_empty()).then(|| value.into())
}

fn add_label(labels: &mut HashMap<PathBuf, SharedString>, path: &Path, label: &str) {
    if let Some(path) = matching_path(path)
        && let Some(label) = metadata_text(label.to_owned())
    {
        labels.entry(path).or_insert(label);
    }
}

fn ncx_labels(entries: &[NavPoint], labels: &mut HashMap<PathBuf, SharedString>) {
    for entry in entries {
        add_label(labels, &entry.content, &entry.label);
        ncx_labels(&entry.children, labels);
    }
}

// EPUB links are archive-relative URLs. Keep their URL encoding until the ZIP lookup.
fn member_path(origin: &Path, href: &str) -> Option<PathBuf> {
    let href = href.trim().split(['?', '#']).next()?;
    if href.is_empty() || href.starts_with("//") || href.split('/').next()?.contains(':') {
        return None;
    }
    let path = if let Some(href) = href.strip_prefix('/') {
        PathBuf::from(href)
    } else {
        origin.parent()?.join(href)
    };
    normalize(&path)
}

fn matching_path(path: &Path) -> Option<PathBuf> {
    let path = path.to_str()?.split(['?', '#']).next()?;
    normalize(Path::new(
        percent_decode_str(path).decode_utf8().ok()?.as_ref(),
    ))
}

fn normalize(path: &Path) -> Option<PathBuf> {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(name) => result.push(name),
            Component::CurDir | Component::RootDir => {}
            Component::ParentDir if result.pop() => {}
            _ => return None,
        }
    }
    Some(result)
}

fn decode(bytes: &[u8]) -> Cow<'_, str> {
    if let Some((little_endian, data)) = match bytes {
        [0xff, 0xfe, rest @ ..] => Some((true, rest)),
        [0xfe, 0xff, rest @ ..] => Some((false, rest)),
        _ => None,
    } {
        let units: Vec<_> = data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| {
                if little_endian {
                    u16::from_le_bytes(pair)
                } else {
                    u16::from_be_bytes(pair)
                }
            })
            .collect();
        return Cow::Owned(String::from_utf16_lossy(&units));
    }
    String::from_utf8_lossy(bytes)
}

pub(crate) fn decode_picture(bytes: &[u8], max_side: u32) -> Option<Picture> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    let image = if image.width().max(image.height()) > max_side {
        image.thumbnail(max_side, max_side)
    } else {
        image
    };
    Some(Picture::from_rgba(image.into_rgba8()))
}

pub(crate) fn parse_blocks(html: &str, image: impl FnMut(&str) -> Option<Picture>) -> Vec<Block> {
    let html = Html::parse_document(html);
    let body = Selector::parse("body").expect("valid body selector");
    let body = html
        .select(&body)
        .next()
        .unwrap_or_else(|| html.root_element());
    let mut layout = Layout {
        image,
        blocks: Vec::new(),
        text: String::new(),
        emphasis: Vec::new(),
        line_numbers: Vec::new(),
        lists: Vec::new(),
        items: Vec::new(),
    };
    layout.walk(body, TextKind::Paragraph, Emphasis::default(), 0);
    layout.flush(TextKind::Paragraph);
    layout.blocks
}

struct OrderedList {
    next: i32,
    step: i32,
}

struct Layout<F> {
    image: F,
    blocks: Vec<Block>,
    text: String,
    emphasis: Vec<(Range<usize>, Emphasis)>,
    line_numbers: Vec<(usize, String)>,
    lists: Vec<Option<OrderedList>>,
    items: Vec<ListPlacement>,
}

impl<F: FnMut(&str) -> Option<Picture>> Layout<F> {
    fn walk(
        &mut self,
        element: ElementRef<'_>,
        inherited: TextKind,
        mut style: Emphasis,
        depth: usize,
    ) {
        let tag = element.value().name();
        if depth >= 128
            || element.attr("hidden").is_some()
            || matches!(tag, "script" | "style" | "head" | "template")
        {
            return;
        }
        if tag == "table" {
            self.flush(inherited);
            self.table(element, style, depth);
            return;
        }
        if inherited == TextKind::Preformatted
            && (self.text.is_empty() || self.text.ends_with('\n'))
            && self
                .line_numbers
                .last()
                .is_none_or(|(offset, _)| *offset != self.text.len())
            && matches!(tag, "code" | "span")
            && element
                .value()
                .has_class("linenos", scraper::CaseSensitivity::CaseSensitive)
        {
            let label = element.text().collect::<String>();
            let label = label.trim();
            if !label.is_empty() && label.bytes().all(|byte| byte.is_ascii_digit()) {
                self.line_numbers.push((self.text.len(), label.to_owned()));
                return;
            }
        }
        let kind = match tag {
            "h1" => Some(TextKind::Heading(1)),
            "h2" => Some(TextKind::Heading(2)),
            "h3" | "h4" | "h5" | "h6" => Some(TextKind::Heading(3)),
            "figcaption" | "caption" => Some(TextKind::Caption),
            "blockquote" => Some(TextKind::Quote),
            "pre" => Some(TextKind::Preformatted),
            "article" | "aside" | "div" | "section" | "p" | "ul" | "ol" | "li" | "figure"
            | "tr" | "dt" | "dd" => Some(inherited),
            _ => None,
        };
        let text_kind = kind.unwrap_or(inherited);
        if kind.is_some() {
            self.flush(inherited);
        }

        match tag {
            "strong" | "b" | "dt" => style.bold = true,
            "code" | "kbd" | "samp" if inherited != TextKind::Preformatted => style.code = true,
            "td" | "th" => {
                if !self.text.is_empty() {
                    self.text.push_str("\u{2003}\u{2003}");
                }
                style.bold |= tag == "th";
            }
            "em" | "i" | "cite" => style.italic = true,
            "ul" => self.lists.push(None),
            "ol" => {
                let reversed = element.attr("reversed").is_some();
                let start = element
                    .attr("start")
                    .and_then(|value| value.parse::<i32>().ok());
                let next = start.unwrap_or_else(|| {
                    if reversed {
                        element
                            .child_elements()
                            .filter(|child| child.value().name() == "li")
                            .count() as i32
                    } else {
                        1
                    }
                });
                self.lists.push(Some(OrderedList {
                    next,
                    step: if reversed { -1 } else { 1 },
                }));
            }
            "li" => {
                let (marker, ordered) = if let Some(Some(list)) = self.lists.last_mut() {
                    let value = element
                        .attr("value")
                        .and_then(|value| value.parse::<i32>().ok())
                        .unwrap_or(list.next);
                    list.next = value.saturating_add(list.step);
                    (format!("{value}.").into(), true)
                } else {
                    ("•".into(), false)
                };
                self.items.push(ListPlacement {
                    depth: self.items.len(),
                    marker: Some(marker),
                    ordered,
                });
            }
            "br" => self.text.push('\n'),
            "hr" => {
                self.flush(inherited);
                self.blocks.push(Block::Rule);
            }
            "img" | "image" => {
                self.flush(inherited);
                if let Some(picture) = element
                    .attr("src")
                    .or_else(|| element.attr("href"))
                    .and_then(&mut self.image)
                {
                    let list = self.list_placement();
                    self.blocks.push(Block::Picture(picture, list));
                } else if let Some(alt) = element.attr("alt") {
                    self.append(alt, style, false);
                }
            }
            _ => {}
        }

        for child in element.children() {
            match child.value() {
                Node::Text(text) => self.append(text, style, text_kind == TextKind::Preformatted),
                Node::Element(_) => {
                    if let Some(child) = ElementRef::wrap(child) {
                        self.walk(child, text_kind, style, depth + 1);
                    }
                }
                _ => {}
            }
        }

        if kind.is_some() {
            self.flush(text_kind);
        }
        match tag {
            "ol" | "ul" => {
                self.lists.pop();
            }
            "li" => {
                self.items.pop();
            }
            _ => {}
        }
    }

    fn table(&mut self, table: ElementRef<'_>, style: Emphasis, depth: usize) {
        let visible = |node: &ElementRef<'_>| node.attr("hidden").is_none();
        let mut rows = Vec::new();
        for group in table.child_elements().filter(visible) {
            match group.value().name() {
                "caption" => self.walk(group, TextKind::Caption, style, depth + 1),
                "thead" | "tbody" | "tfoot" => {
                    let start = rows.len();
                    for row in group.child_elements().filter(visible) {
                        if row.value().name() == "tr" {
                            rows.push((row, group.value().name() == "thead", 0));
                        }
                    }
                    let end = rows.len();
                    for row in &mut rows[start..] {
                        row.2 = end;
                    }
                }
                "tr" => rows.push((group, false, rows.len() + 1)),
                _ => {}
            }
        }

        // Bound publisher-provided spans before creating GPUI grid tracks.
        const MAX_COLS: usize = 256;
        let mut occupied_until = [0; MAX_COLS];
        let mut cells = Vec::new();
        let mut columns = 0;
        for (r, (row, heading, end)) in rows.into_iter().enumerate() {
            let mut col = 0;
            for cell in row
                .child_elements()
                .filter(visible)
                .filter(|c| matches!(c.value().name(), "td" | "th"))
            {
                let span = |name| {
                    cell.attr(name)
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .unwrap_or(1)
                };
                let height = match span("rowspan") {
                    0 => end - r,
                    n => n.min(end - r),
                };
                let width = span("colspan").clamp(1, MAX_COLS);
                while col < MAX_COLS && occupied_until[col] > r {
                    col += 1;
                }
                if col == MAX_COLS || end >= i16::MAX as usize {
                    // Preserve the text of oversized tables without allocating a huge grid.
                    for child in table.child_elements().filter(visible) {
                        if child.value().name() != "caption" {
                            self.walk(child, TextKind::Paragraph, style, depth + 1);
                        }
                    }
                    return;
                }
                let right = (col + width).min(MAX_COLS);
                let right = (col..right)
                    .find(|&c| occupied_until[c] > r)
                    .unwrap_or(right);
                occupied_until[col..right].fill(r + height);
                cells.push((
                    cell,
                    TableCell {
                        row: r as i16 + 1..(r + height) as i16 + 1,
                        column: col as i16 + 1..right as i16 + 1,
                        header: heading || cell.value().name() == "th",
                        offset: 0,
                        blocks: Vec::new(),
                    },
                ));
                columns = columns.max(right);
                col = right;
            }
        }
        if cells.is_empty() {
            return;
        }

        let list = self.list_placement();
        let outer_items = std::mem::take(&mut self.items);
        let mut text = String::new();
        let mut row = 1;
        let mut column = 1;
        let cells = cells
            .into_iter()
            .map(|(node, mut cell)| {
                if row != cell.row.start {
                    text.push('\n');
                    row = cell.row.start;
                    column = 1;
                }
                text.extend(std::iter::repeat_n(
                    '\t',
                    (cell.column.start - column) as usize,
                ));
                column = cell.column.start;
                cell.offset = text.len();
                let start = self.blocks.len();
                self.walk(node, TextKind::Paragraph, style, depth + 2);
                self.flush(TextKind::Paragraph);
                cell.blocks = self.blocks.split_off(start);
                for (i, value) in cell.blocks.iter().filter_map(Block::text).enumerate() {
                    if i > 0 {
                        text.push('\n');
                    }
                    text.push_str(value);
                }
                cell
            })
            .collect();
        self.items = outer_items;
        self.blocks.push(Block::Table(
            Table {
                columns: columns as u16,
                cells,
                text,
            },
            list,
        ));
    }

    fn list_placement(&mut self) -> Option<ListPlacement> {
        self.items.last_mut().map(|item| ListPlacement {
            depth: item.depth,
            marker: item.marker.take(),
            ordered: item.ordered,
        })
    }

    fn append(&mut self, text: &str, style: Emphasis, preserve: bool) {
        let start = self.text.len();
        if preserve {
            self.text.push_str(text);
        } else {
            for ch in text.chars() {
                if matches!(ch, ' ' | '\t' | '\r' | '\n' | '\u{c}') {
                    if !self.text.is_empty() && !self.text.ends_with([' ', '\n']) {
                        self.text.push(' ');
                    }
                } else {
                    self.text.push(ch);
                }
            }
        }
        let end = self.text.len();
        if style != Emphasis::default() && start < end {
            if let Some((range, previous)) = self.emphasis.last_mut()
                && *previous == style
                && range.end == start
            {
                range.end = end;
            } else {
                self.emphasis.push((start..end, style));
            }
        }
    }

    fn flush(&mut self, kind: TextKind) {
        let line_numbers = std::mem::take(&mut self.line_numbers);
        let end = if kind == TextKind::Preformatted {
            let last_numbered_line = line_numbers.last().map_or(0, |(offset, _)| *offset);
            self.text
                .trim_end_matches('\n')
                .len()
                .max(last_numbered_line)
        } else {
            self.text.trim_end_matches([' ', '\n']).len()
        };
        self.text.truncate(end);
        if self.text.is_empty() {
            self.emphasis.clear();
        } else {
            self.emphasis.retain(|(range, _)| range.start < end);
            if let Some((range, _)) = self.emphasis.last_mut() {
                range.end = range.end.min(end);
            }
            let list = self.list_placement();
            let line_numbers = if line_numbers.is_empty() {
                None
            } else {
                let mut labels = line_numbers.iter().peekable();
                let mut offset = 0;
                let gutter = self.text.split('\n').map(|line| {
                    let label = labels.next_if(|(start, _)| *start == offset);
                    offset += line.len() + 1;
                    label.map_or("", |(_, label)| label.as_str())
                });
                Some(gutter.collect::<Vec<_>>().join("\n").into())
            };
            self.blocks.push(Block::Text {
                kind,
                text: std::mem::take(&mut self.text).into(),
                emphasis: std::mem::take(&mut self.emphasis),
                list,
                line_numbers,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        document::Content,
        selection::{Location, Selection},
    };

    #[test]
    fn decode_utf16_bom_and_ignore_an_incomplete_last_unit() {
        for little in [true, false] {
            let mut bytes = if little {
                vec![0xff, 0xfe]
            } else {
                vec![0xfe, 0xff]
            };
            for unit in "π📖".encode_utf16() {
                bytes.extend(if little {
                    unit.to_le_bytes()
                } else {
                    unit.to_be_bytes()
                });
            }
            bytes.push(0x41);
            assert_eq!(decode(&bytes), "π📖");
        }
    }

    #[test]
    fn numbered_code_selection_keeps_only_code() {
        let blocks = parse_blocks(
            "<pre><code></code><code class='linenos'> 9 </code><code>127.0.0.1</code>\n\
             <code class='linenos'>10 </code>\n\
             <span class='linenos'>11</span>  <em>port</em> = 22\n\
             continuation\n\
             <code class='linenos'>12 </code>\n</pre>\
             <pre>1 + 2\n2 * 3</pre>",
            |_| None,
        );
        let [
            Block::Text { line_numbers, .. },
            Block::Text {
                line_numbers: None, ..
            },
        ] = blocks.as_slice()
        else {
            panic!("expected a numbered code block followed by ordinary code");
        };
        assert_eq!(
            line_numbers.as_ref().map(AsRef::as_ref),
            Some("9\n10\n11\n\n12")
        );

        let content = Content::Epub(blocks);
        let full = Selection::all(&content).unwrap();
        assert_eq!(
            full.text(&content),
            "127.0.0.1\n\n  port = 22\ncontinuation\n\n\n1 + 2\n2 * 3"
        );
        let partial = Selection {
            anchor: Location(0, 4),
            end: Location(0, "127.0.0.1\n\n  port".len()),
        };
        assert_eq!(partial.text(&content), "0.0.1\n\n  port");
    }

    #[test]
    fn list_markers_follow_the_first_content_block_and_preserve_numbering() {
        let blocks = parse_blocks(
            "<ol start='4'><li><p>First <em>item</em></p><p>Continuation</p>
             <ul><li><p>Nested item</p></li></ul></li>
             <li value='11'>Second item</li><li>Third item</li></ol><p>After the list</p>",
            |_| None,
        );
        let rows: Vec<_> = blocks
            .iter()
            .map(|block| {
                let Block::Text { text, list, .. } = block else {
                    panic!("expected text")
                };
                (
                    text.as_ref(),
                    list.as_ref()
                        .map(|list| (list.depth, list.marker.as_ref().map(AsRef::<str>::as_ref))),
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("First item", Some((0, Some("4.")))),
                ("Continuation", Some((0, None))),
                ("Nested item", Some((1, Some("•")))),
                ("Second item", Some((0, Some("11.")))),
                ("Third item", Some((0, Some("12.")))),
                ("After the list", None),
            ]
        );
    }
    #[test]
    fn table_preserves_spans_headers_and_selection_order() {
        let blocks = parse_blocks(
            "<p>Before</p><table><caption>Costs</caption>
            <thead><tr><td>Type</td><th colspan='2'>Time</th></tr></thead>
            <tbody><tr><th rowspan='2'>Tree</th><td><code>α</code></td><td>β</td></tr>
            <tr><td></td><td><p>Fast</p><p>Slow</p></td></tr>
            <tr hidden><td>Skip</td></tr></tbody></table><p>After</p>",
            |_| None,
        );
        let Block::Table(table, _) = &blocks[2] else {
            panic!("table expected")
        };
        assert_eq!(table.columns, 3);
        assert_eq!(table.cells.len(), 7);
        assert!(table.cells[0].header);
        assert_eq!(table.cells[1].column, 2..4);
        assert_eq!(table.cells[2].row, 2..4);
        assert_eq!(table.cells[5].column, 2..3);
        assert_eq!(table.text, "Type\tTime\nTree\tα\tβ\n\t\tFast\nSlow");
        let selection = Selection {
            anchor: Location(2, table.cells[6].offset + 4),
            end: Location(2, table.cells[3].offset),
        };
        let content = Content::Epub(blocks);
        assert_eq!(selection.text(&content), "α\tβ\n\t\tFast");
        assert_eq!(
            Selection::all(&content).unwrap().text(&content),
            "Before\n\nCosts\n\nType\tTime\nTree\tα\tβ\n\t\tFast\nSlow\n\nAfter"
        );
    }

    #[test]
    fn rowspans_stop_at_group_boundaries_and_code_keeps_its_indentation() {
        let blocks = parse_blocks("<table><tbody><tr><td rowspan='0'>X</td><td>Y</td></tr>
            <tr><td>Z</td></tr></tbody><tbody><tr><td><pre><span class='linenos'>1</span>  hi</pre></td></tr></tbody></table>", |_| None);
        let Block::Table(table, _) = &blocks[0] else {
            panic!("table expected")
        };
        assert_eq!(table.cells[0].row, 1..3);
        assert_eq!(table.cells[3].column, 1..2);
        assert_eq!(table.text, "X\tY\n\tZ\n  hi");
    }
}
