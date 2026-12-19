use crate::{Loaded, Position, Reader};
use gpui::{AppContext, Context, Window};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    tabs: Vec<(PathBuf, Position)>,
    active: usize,
    split: Option<[usize; 2]>,
    recent: Vec<PathBuf>,
    pub window_size: Option<[f32; 2]>,
}

pub fn dimensions(window: &Window) -> [f32; 2] {
    let size = window.viewport_size();
    [size.width.into(), size.height.into()]
}

impl Reader {
    pub fn remember_active(&mut self) {
        if let Some(book) = self.book() {
            let path = book.path.clone();
            self.recent.retain(|p| p != &path);
            self.recent.insert(0, path);
            self.recent.truncate(50);
        }
    }

    pub fn save_session(&self) {
        // Closing during a restore must not replace the previous session with an empty one.
        if self.restoring {
            return;
        }
        let session = Session {
            tabs: self
                .tabs
                .iter()
                .map(|b| (b.path.clone(), b.position()))
                .collect(),
            active: self.active_tab,
            split: self.split,
            recent: self.recent.clone(),
            window_size: Some(self.window_size),
        };
        if self.storage.save_session(&session).is_err() {
            eprintln!("Could not save the reading session.");
        }
    }

    pub fn restore(
        &mut self,
        session: Session,
        requested: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Session {
            tabs,
            active,
            split,
            recent,
            ..
        } = session;
        self.recent = recent;
        if tabs.is_empty() {
            if let Some(path) = requested {
                self.open(path, window, cx);
            }
            return;
        }
        self.restoring = true;
        self.opening = true;
        let storage = self.storage.clone();
        let root = self.settings.notes_dir.clone();
        let job = cx.background_spawn(async move {
            tabs.into_iter()
                .map(|(path, pos)| Loaded::open(path, Some(pos), &storage, &root).ok())
                .collect::<Vec<_>>()
        });
        cx.spawn_in(window, async move |reader, cx| {
            let loaded = job.await;
            reader
                .update_in(cx, |reader, window, cx| {
                    reader.restoring = false;
                    reader.opening = false;
                    // Remap indices when books have moved or become unreadable.
                    let mut indices = Vec::new();
                    for item in loaded {
                        indices.push(item.map(|loaded| {
                            reader.tabs.push(loaded.into_book(&reader.settings));
                            reader.tabs.len() - 1
                        }));
                    }
                    let index = |i: usize| indices.get(i).copied().flatten();
                    reader.split = split
                        .and_then(|[a, b]| Some([index(a)?, index(b)?]))
                        .filter(|[a, b]| a != b);
                    let current = index(active).unwrap_or(0);
                    reader.active_tab = current;
                    reader.select_tab(current, window, cx);
                    if reader.tabs.len() < indices.len() {
                        reader.error =
                            Some("Some books could not be reopened. Check History.".into());
                    }
                    if let Some(path) = requested {
                        reader.open(path, window, cx);
                    }
                    reader.open_next(window, cx);
                    cx.notify();
                })
                .ok();
        })
        .detach();
    }
}
