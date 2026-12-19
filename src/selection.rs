use std::{cell::Cell, ops::Range, rc::Rc};

use gpui::{Bounds, FontStyle, FontWeight, HighlightStyle, Pixels, Point, TextLayout, rgb};

use crate::{
    document::{Content, Emphasis},
    pdf,
    settings::Colors,
};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct Location(pub usize, pub usize);

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Selection {
    pub anchor: Location,
    pub end: Location,
}

impl Selection {
    // PDF block numbers are page offsets from the first selected page.
    // Single-page selections keep the existing notebook representation.
    pub fn pdf_part(self, page: usize, len: usize) -> Option<Self> {
        let range = self.range(page, len);
        (!range.is_empty()).then_some(Self {
            anchor: Location(0, range.start),
            end: Location(0, range.end),
        })
    }

    pub fn last_block(self) -> usize {
        self.anchor.0.max(self.end.0)
    }

    pub fn valid_for(self, content: &Content) -> bool {
        [self.anchor, self.end]
            .into_iter()
            .all(|Location(i, byte)| {
                let value = match content {
                    Content::Epub(blocks) => blocks.get(i).and_then(|block| block.text()),
                    Content::Pdf(page) if i == 0 => {
                        page.text.as_ref().map(|text| text.content.as_str())
                    }
                    _ => None,
                };
                value.is_some_and(|s| s.is_char_boundary(byte))
            })
    }

    pub fn range(self, block: usize, len: usize) -> Range<usize> {
        let start = self.anchor.min(self.end);
        let end = self.anchor.max(self.end);
        if block < start.0 || block > end.0 || start == end {
            return 0..0;
        }
        let from = if block == start.0 {
            start.1.min(len)
        } else {
            0
        };
        let to = if block == end.0 { end.1.min(len) } else { len };
        from..to
    }

    pub fn text(self, content: &Content) -> String {
        match content {
            Content::Epub(blocks) => blocks
                .iter()
                .enumerate()
                .filter_map(|(index, block)| {
                    let text = block.text()?;
                    let range = self.range(index, text.len());
                    text.get(range).filter(|s| !s.is_empty())
                })
                .collect::<Vec<_>>()
                .join("\n\n"),
            Content::Pdf(page) => page
                .text
                .as_ref()
                .map(|text| {
                    text.content
                        .get(self.range(0, text.content.len()))
                        .unwrap_or_default()
                        .to_owned()
                })
                .unwrap_or_default(),
        }
    }

    pub fn all(content: &Content) -> Option<Self> {
        let (first, last, last_len) = match content {
            Content::Epub(blocks) => {
                let mut text_blocks = blocks
                    .iter()
                    .enumerate()
                    .filter_map(|(index, block)| block.text().map(|text| (index, text.len())));
                let (first, len) = text_blocks.next()?;
                let (last, last_len) = text_blocks.next_back().unwrap_or((first, len));
                (first, last, last_len)
            }
            Content::Pdf(page) => (0, 0, page.text.as_ref()?.content.len()),
        };
        Some(Self {
            anchor: Location(first, 0),
            end: Location(last, last_len),
        })
    }
}

type MeasuredBounds = Rc<Cell<Option<Bounds<Pixels>>>>;

#[derive(Default)]
pub struct Geometry {
    pub width: f32,
    pub marks: Vec<Selection>,
    pub pictures: Vec<(crate::document::Picture, MeasuredBounds)>,
    pub text: Vec<(Location, TextLayout)>,
    pub pdf: std::collections::BTreeMap<usize, MeasuredBounds>,
    pub track: MeasuredBounds,
}

impl Geometry {
    pub fn location(
        &self,
        index: usize,
        content: &Content,
        point: Point<Pixels>,
        dragging: bool,
    ) -> Option<Location> {
        match content {
            Content::Epub(blocks) => {
                // Table cells share a row and may have different heights. Use
                // both axes when finding the nearest layout during a drag.
                let distance = |layout: &TextLayout| {
                    let bounds = layout.bounds();
                    let dx = f32::from(point.x - point.x.clamp(bounds.left(), bounds.right()));
                    let dy = f32::from(point.y - point.y.clamp(bounds.top(), bounds.bottom()));
                    dx * dx + dy * dy
                };
                let (Location(index, offset), layout) = self
                    .text
                    .iter()
                    .find(|(_, layout)| layout.bounds().contains(&point))
                    .or_else(|| {
                        if dragging {
                            self.text
                                .iter()
                                .min_by(|(_, a), (_, b)| distance(a).total_cmp(&distance(b)))
                        } else {
                            None
                        }
                    })?;
                let local = layout.index_for_position(point).unwrap_or_else(|i| i);
                let text = blocks[*index].text()?;
                let byte =
                    text.floor_char_boundary((offset + local.min(layout.len())).min(text.len()));
                Some(Location(*index, byte))
            }
            Content::Pdf(page) => self.pdf_location(index, page.text.as_ref()?, point, dragging),
        }
    }

    pub fn pdf_location(
        &self,
        index: usize,
        text: &pdf::Text,
        point: Point<Pixels>,
        dragging: bool,
    ) -> Option<Location> {
        let bounds = self.pdf.get(&index)?.get()?;
        if !dragging && !bounds.contains(&point) {
            return None;
        }
        let w = f32::from(bounds.size.width);
        let h = f32::from(bounds.size.height);
        let x = f32::from(point.x - bounds.left()) / w;
        let y = f32::from(point.y - bounds.top()) / h;
        let distance = |glyph: &pdf::Glyph| {
            let [l, t, r, b] = glyph.rect;
            let dx = (x - x.clamp(l, r)) * w;
            let dy = (y - y.clamp(t, b)) * h;
            dx * dx + dy * dy
        };
        let glyph = text
            .glyphs
            .iter()
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))?;
        if !dragging && distance(glyph) > 25. {
            return None;
        }
        let [l, t, r, b] = glyph.rect;
        let [dx, dy] = text.direction;
        let trailing = dx * (x - (l + r) / 2.) + dy * (y - (t + b) / 2.) > 0.;
        let byte = if trailing {
            glyph.range.end
        } else {
            glyph.range.start
        };
        Some(Location(0, byte))
    }
}

pub fn highlights(
    emphasis: &[(Range<usize>, Emphasis)],
    selected: Range<usize>,
    marked: &[Range<usize>],
    colors: Colors,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut edges = emphasis
        .iter()
        .flat_map(|(range, _)| [range.start, range.end])
        .collect::<Vec<_>>();
    if !selected.is_empty() {
        edges.extend([selected.start, selected.end]);
    }
    for range in marked {
        edges.extend([range.start, range.end]);
    }
    edges.sort_unstable();
    edges.dedup();
    edges
        .windows(2)
        .filter_map(|pair| {
            let start = pair[0];
            let index = emphasis.partition_point(|(range, _)| range.end <= start);
            let style = emphasis
                .get(index)
                .filter(|(range, _)| range.contains(&start))
                .map(|(_, style)| *style)
                .unwrap_or_default();
            let selected = selected.contains(&start);
            let saved = marked.iter().any(|r| r.contains(&start));
            (saved || selected || style != Emphasis::default()).then_some((
                start..pair[1],
                HighlightStyle {
                    font_weight: style.bold.then_some(FontWeight::BOLD),
                    font_style: style.italic.then_some(FontStyle::Italic),
                    color: style.code.then(|| rgb(colors.inline_code).into()),
                    background_color: if selected {
                        Some(rgb(colors.selection).into())
                    } else if saved {
                        Some(gpui::rgba((colors.highlight << 8) | 0x66).into())
                    } else {
                        style.code.then(|| rgb(colors.code).into())
                    },
                    ..Default::default()
                },
            ))
        })
        .collect()
}

#[cfg(test)]
mod pdf_tests {
    use super::*;
    #[test]
    fn splits_forward_and_backward_across_utf8_pages() {
        let a = Location(0, 2);
        let b = Location(1, 4);
        for (anchor, end) in [(a, b), (b, a)] {
            let s = Selection { anchor, end };
            assert_eq!(&"éabc"[s.pdf_part(0, 5).unwrap().range(0, 5)], "abc");
            assert_eq!(&"📖yz"[s.pdf_part(1, 6).unwrap().range(0, 6)], "📖");
            assert!(s.pdf_part(2, 7).is_none());
        }
    }
}
