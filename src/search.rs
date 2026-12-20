use crate::{
    document::Source,
    pdf,
    selection::{Location, Selection},
};
use regex::RegexBuilder;

#[derive(Default)]
pub struct Index(Vec<Section>);

struct Section {
    index: usize,
    text: String,
    offsets: Vec<(usize, usize)>,
}

pub struct Hit {
    pub index: usize,
    pub selection: Selection,
    pub preview: String,
}

impl Section {
    fn location(&self, byte: usize) -> Location {
        let slot = self.offsets.partition_point(|(start, _)| *start <= byte);
        let (start, block) = self.offsets[slot - 1];
        Location(block, byte - start)
    }
}

impl Index {
    pub fn build(source: &Source) -> Self {
        match source {
            Source::Pdf { path, ocr, .. } => Self(
                pdf::search_text(path, ocr)
                    .into_iter()
                    .enumerate()
                    .map(|(index, text)| Section {
                        index,
                        text,
                        offsets: vec![(0, 0)],
                    })
                    .collect(),
            ),
            Source::Epub(book) => Self::index_sections(source.len(), |i| book.blocks(i, true)),
            Source::Text(book) => Self::index_sections(source.len(), |i| book.blocks(i, true)),
        }
    }

    fn index_sections(
        count: usize,
        load: impl Fn(usize) -> anyhow::Result<Vec<crate::document::Block>>,
    ) -> Self {
        let mut sections = Vec::new();
        for index in 0..count {
            let Ok(blocks) = load(index) else {
                continue;
            };
            let mut text = String::new();
            let mut offsets = Vec::new();
            for (block, item) in blocks.iter().enumerate() {
                if let Some(value) = item.text().filter(|v| !v.is_empty()) {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    offsets.push((text.len(), block));
                    text.push_str(value);
                }
            }
            sections.push(Section {
                index,
                text,
                offsets,
            });
        }
        Self(sections)
    }

    pub fn empty(&self) -> bool {
        self.0.iter().all(|section| section.text.is_empty())
    }

    pub fn find(&self, query: &str) -> Vec<Hit> {
        let mut hits = Vec::new();
        let pattern = query
            .split_whitespace()
            .map(regex::escape)
            .collect::<Vec<_>>()
            .join(r"\s+");
        if pattern.is_empty() {
            return hits;
        }
        let Ok(re) = RegexBuilder::new(&pattern).case_insensitive(true).build() else {
            return hits;
        };
        for section in &self.0 {
            let text = &section.text;
            for m in re.find_iter(text) {
                let left = text.ceil_char_boundary(m.start().saturating_sub(36));
                let right = text.floor_char_boundary((m.end() + 90).min(text.len()));
                hits.push(Hit {
                    index: section.index,
                    selection: Selection {
                        anchor: section.location(m.start()),
                        end: section.location(m.end()),
                    },
                    preview: text[left..right]
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" "),
                });
                if hits.len() == 1000 {
                    return hits;
                }
            }
        }
        hits
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn literal_unicode_phrase_across_blocks() {
        let index = Index(vec![Section {
            index: 2,
            text: "π[2]\nRust. π[2] rust".into(),
            offsets: vec![(0, 1), (6, 3)],
        }]);
        let hits = index.find("Π[2] rust");
        assert_eq!(hits.len(), 2);
        assert!(hits[0].selection.anchor == Location(1, 0));
        assert!(hits[0].selection.end == Location(3, 4));
        assert!(index.find("  ").is_empty());
    }
}
