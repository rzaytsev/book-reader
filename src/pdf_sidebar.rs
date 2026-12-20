use crate::{Reader, document::Picture, pdf};
use gpui::{App, AppContext, Context, Task, Window};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ops::Range,
    sync::Arc,
};

#[derive(Default)]
pub struct Sidebar {
    pub detecting: bool,
    pub previews: bool,
    pub folded: HashSet<usize>,
    pub rows: Option<Arc<Vec<usize>>>,
    pub images: BTreeMap<usize, Option<Picture>>,
    pending: HashMap<usize, Task<()>>,
}

impl Sidebar {
    pub fn clear_images(&mut self, window: &mut Window, cx: &mut App) {
        self.pending.clear();
        for picture in std::mem::take(&mut self.images).into_values().flatten() {
            cx.drop_image(picture.image, Some(window));
        }
    }
}

pub fn visible_rows(depths: impl Iterator<Item = usize>, folded: &HashSet<usize>) -> Vec<usize> {
    let mut hidden = None;
    let mut rows = Vec::new();
    for (i, depth) in depths.enumerate() {
        if hidden.is_some_and(|parent| depth > parent) {
            continue;
        }
        rows.push(i);
        hidden = folded.contains(&i).then_some(depth);
    }
    rows
}

impl Reader {
    pub fn toggle_previews(&mut self, cx: &mut Context<Self>) {
        let book = &mut self.tabs[self.active_tab];
        book.sidebar.previews = !book.sidebar.previews;
        book.contents_row = None;
        cx.notify();
    }

    pub fn fold(&mut self, index: usize, cx: &mut Context<Self>) {
        let book = &mut self.tabs[self.active_tab];
        let sidebar = &mut book.sidebar;
        if !sidebar.folded.remove(&index) {
            sidebar.folded.insert(index);
        }
        sidebar.rows = None;
        cx.notify();
    }

    pub fn thumbnails(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let book = &mut self.tabs[self.active_tab];
        let sidebar = &mut book.sidebar;
        if sidebar.images.len() > range.len() + 12 {
            for (_, pic) in sidebar.images.extract_if(.., |i, _| !range.contains(i)) {
                if let Some(pic) = pic {
                    cx.drop_image(pic.image, Some(window));
                }
            }
        }
        for index in range {
            if sidebar.pending.len() >= 3 {
                break;
            }
            if sidebar.images.contains_key(&index) || sidebar.pending.contains_key(&index) {
                continue;
            }
            let source = book.source.clone();
            let crate::Source::Pdf { path, .. } = source.as_ref() else {
                return;
            };
            let path = path.clone();
            let load = cx.background_spawn(async move {
                pdf::raster(&path, index, 280).ok().map(|p| p.picture)
            });
            let task = cx.spawn(async move |reader, cx| {
                let pic = load.await;
                reader
                    .update(cx, |reader, cx| {
                        if let Some(book) = reader
                            .tabs
                            .iter_mut()
                            .find(|b| Arc::ptr_eq(&source, &b.source))
                        {
                            book.sidebar.pending.remove(&index);
                            book.sidebar.images.insert(index, pic);
                            cx.notify();
                        }
                    })
                    .ok();
            });
            sidebar.pending.insert(index, task);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn folding_preserves_siblings_and_nested_state() {
        let rows = |folded| visible_rows([0, 1, 2, 1, 0, 1].into_iter(), &folded);
        assert_eq!(rows(HashSet::from([0, 1])), [0, 4, 5]);
        assert_eq!(rows(HashSet::from([1])), [0, 1, 3, 4, 5]);
    }
}
