use crate::*;
use gpui::{App, KeyBinding, Keystroke};
use std::collections::BTreeMap;

pub type Overrides = BTreeMap<String, String>;
const READ: &str = "BookReader && !LibraryPicker";
const INPUT: &str = "LibraryPicker";
const REVIEW: &str = "CardReview";
const READER: &str = "BookReader";
const SETTINGS: &str = "BookSettings";
const GLOBAL: &str = "";

pub struct Shortcut {
    pub id: &'static str,
    pub label: &'static str,
    pub default: &'static str,
    context: &'static str,
    binding: fn(&str, Option<&str>) -> KeyBinding,
}

macro_rules! key {
    ($id:literal,$label:literal,$default:literal,$context:expr,$action:expr) => {
        Shortcut {
            id: $id,
            label: $label,
            default: $default,
            context: $context,
            binding: |value, context| KeyBinding::new(value, $action, context),
        }
    };
}

pub const KEYS: &[Shortcut] = &[
    key!("open", "Open book", "cmd-o", READ, OpenBook),
    key!("library", "Quick Open", "cmd-j", READ, QuickOpen),
    key!("settings", "Settings", "cmd-,", READ, ShowPreferences),
    key!(
        "close",
        "Close tab or panel",
        "cmd-shift-w",
        READER,
        CloseTab
    ),
    key!(
        "settings-close",
        "Close Settings",
        "cmd-w",
        SETTINGS,
        CloseWindow
    ),
    key!("window", "Close window", "cmd-w", READER, CloseWindow),
    key!("quit", "Quit", "cmd-q", GLOBAL, Quit),
    key!(
        "contents",
        "Toggle contents",
        "cmd-shift-1",
        READ,
        ToggleContents
    ),
    key!("focus-mode", "Focus mode", "cmd-shift-f", READ, ToggleFocus),
    key!("trim", "Trim PDF margins", "cmd-shift-m", READ, ToggleTrim),
    key!("split", "Toggle split view", "cmd-\\", READ, ToggleSplit),
    key!("find", "Find in book", "cmd-f", READ, FindInBook),
    key!("bookmark", "Bookmark position", "cmd-d", READ, Bookmark),
    key!("notebook", "Notebook", "cmd-shift-b", READ, ShowNotebook),
    key!("chat", "Ask ChatGPT", "cmd-shift-g", READ, AskChat),
    key!("back", "Back", "cmd-[", READ, GoBack),
    key!("forward", "Forward", "cmd-]", READ, GoForward),
    key!(
        "previous",
        "Previous section or page",
        "left",
        READ,
        Previous
    ),
    key!("next", "Next section or page", "right", READ, Next),
    key!("down", "Scroll down", "j", READ, LineDown),
    key!("up", "Scroll up", "k", READ, LineUp),
    key!("screen-down", "Screen down", "ctrl-d", READ, ScrollDown),
    key!("screen-up", "Screen up", "ctrl-u", READ, ScrollUp),
    key!(
        "page-down",
        "Screen down · alternate",
        "pagedown",
        READ,
        ScrollDown
    ),
    key!("page-up", "Screen up · alternate", "pageup", READ, ScrollUp),
    key!(
        "space-down",
        "Screen down · alternate 2",
        "space",
        READ,
        ScrollDown
    ),
    key!(
        "space-up",
        "Screen up · alternate 2",
        "shift-space",
        READ,
        ScrollUp
    ),
    key!("copy", "Copy selection", "cmd-c", READ, CopySelection),
    key!(
        "options",
        "Selection menu",
        "cmd-shift-c",
        READ,
        CopyOptions
    ),
    key!(
        "dismiss",
        "Dismiss menu, zoom or seek",
        "escape",
        READ,
        MenuAction::Dismiss
    ),
    key!(
        "menu-up",
        "Scroll up / previous selection action",
        "up",
        READ,
        MenuAction::Up
    ),
    key!(
        "menu-down",
        "Scroll down / next selection action",
        "down",
        READ,
        MenuAction::Down
    ),
    key!(
        "menu-choose",
        "Run selection action",
        "enter",
        READ,
        MenuAction::Choose
    ),
    key!("select", "Select all text", "cmd-a", READ, SelectAllText),
    key!("zoom-in", "Zoom in", "cmd-=", READ, ZoomIn),
    key!("zoom-out", "Zoom out", "cmd--", READ, ZoomOut),
    key!("zoom-reset", "Reset zoom", "cmd-0", READ, ResetZoom),
    key!("tab1", "Select tab 1", "cmd-1", READ, SelectTab(0)),
    key!("tab2", "Select tab 2", "cmd-2", READ, SelectTab(1)),
    key!("tab3", "Select tab 3", "cmd-3", READ, SelectTab(2)),
    key!("tab4", "Select tab 4", "cmd-4", READ, SelectTab(3)),
    key!("tab5", "Select tab 5", "cmd-5", READ, SelectTab(4)),
    key!("tab6", "Select tab 6", "cmd-6", READ, SelectTab(5)),
    key!("tab7", "Select tab 7", "cmd-7", READ, SelectTab(6)),
    key!("tab8", "Select tab 8", "cmd-8", READ, SelectTab(7)),
    key!("tab9", "Select tab 9", "cmd-9", READ, SelectTab(8)),
    key!(
        "confirm",
        "Confirm or send",
        "enter",
        INPUT,
        library::Choose
    ),
    key!("cancel", "Dismiss panel", "escape", INPUT, library::Cancel),
    key!("prev-result", "Previous result", "up", INPUT, library::Up),
    key!("next-result", "Next result", "down", INPUT, library::Down),
    key!("left", "Move cursor left", "left", INPUT, library::Left),
    key!("right", "Move cursor right", "right", INPUT, library::Right),
    key!(
        "backspace",
        "Delete backward",
        "backspace",
        INPUT,
        library::Backspace
    ),
    key!(
        "delete",
        "Delete forward",
        "delete",
        INPUT,
        library::ForwardDelete
    ),
    key!(
        "input-select",
        "Select input text",
        "cmd-a",
        INPUT,
        library::SelectAll
    ),
    key!("input-paste", "Paste", "cmd-v", INPUT, library::Paste),
    key!(
        "input-copy",
        "Copy input text",
        "cmd-c",
        INPUT,
        library::Copy
    ),
    key!(
        "review",
        "Review due cards",
        "cmd-r",
        INPUT,
        library::ReviewDue
    ),
    key!("again", "Review again", "1", REVIEW, library::Again),
    key!("remembered", "Remembered", "2", REVIEW, library::Remembered),
];

impl Shortcut {
    pub fn value<'a>(&self, map: &'a Overrides) -> &'a str {
        map.get(self.id).map(String::as_str).unwrap_or(self.default)
    }
    fn overlaps(&self, other: &Self) -> bool {
        match (self.context, other.context) {
            (GLOBAL, _) | (_, GLOBAL) => true,
            (SETTINGS, b) => b == SETTINGS,
            (_, SETTINGS) => false,
            (READER, _) | (_, READER) => true,
            (READ, b) => b == READ,
            (_, READ) => false,
            _ => true,
        }
    }

    pub fn conflict(&self, value: &str, map: &Overrides) -> Option<&'static str> {
        let target = Keystroke::parse(value).ok()?;
        KEYS.iter()
            .find(|k| {
                k.id != self.id
                    && k.overlaps(self)
                    && Keystroke::parse(k.value(map)).is_ok_and(|v| v == target)
            })
            .map(|k| k.label)
    }
}

pub fn sanitize(map: &mut Overrides) {
    map.retain(|id, key| {
        KEYS.iter().any(|k| k.id == id)
            && !key.is_empty()
            && !key.contains(char::is_whitespace)
            && Keystroke::parse(key).is_ok()
    });
    while let Some(k) = KEYS
        .iter()
        .find(|k| map.contains_key(k.id) && k.conflict(k.value(map), map).is_some())
    {
        map.remove(k.id);
    }
}

pub fn install(cx: &mut App, map: &Overrides) {
    cx.clear_key_bindings();
    cx.bind_keys(
        KEYS.iter()
            .map(|k| (k.binding)(k.value(map), (!k.context.is_empty()).then_some(k.context))),
    );
    crate::set_menus(cx);
}

impl Settings {
    pub fn shortcut(&self, id: &str) -> String {
        KEYS.iter()
            .find(|k| k.id == id)
            .and_then(|k| Keystroke::parse(k.value(&self.shortcuts)).ok())
            .map(|k| k.to_string())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_are_valid_in_their_context() {
        let map = Overrides::new();
        for key in KEYS {
            assert!(Keystroke::parse(key.default).is_ok());
            assert_eq!(key.conflict(key.default, &map), None, "{}", key.id);
        }
    }

    #[test]
    fn custom_shortcuts_round_trip_and_reject_collisions() {
        let mut s = Settings::default();
        s.shortcuts.insert("find".into(), "cmd-p".into());
        s.shortcuts.insert("up".into(), "j".into());
        s.shortcuts.insert("library".into(), "ctrl- ".into());
        let mut loaded: Settings =
            serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        sanitize(&mut loaded.shortcuts);
        assert_eq!(loaded.shortcuts.len(), 1);
        assert_eq!(loaded.shortcuts["find"], "cmd-p");
        let find = KEYS.iter().find(|k| k.id == "find").unwrap();
        assert_eq!(find.conflict("cmd-q", &loaded.shortcuts), Some("Quit"));
        assert_eq!(find.conflict("cmd-v", &loaded.shortcuts), None);
    }
}
