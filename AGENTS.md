# Book Reader development guide

Book Reader is a local macOS app built with Rust 2024 and GPUI. Read [README.md](README.md) for user workflows and shortcuts. Keep that guide current when behavior changes.

## Source map

- `src/main.rs` owns the GPUI window, tab state, keyboard actions, asynchronous page loads and position saves.
- `src/session.rs` saves and restores open tabs, split panes and recent files. Verify window close, Dock reopen and quit separately.
- `src/view.rs` draws the reader, contents, panes, menus, progress controls and image viewer. `src/icons.rs` supplies assets.
- `src/document.rs` defines the document model. `src/formats.rs` detects formats, reads FB2 archives and runs DjVuLibre. Keep the original path for notes and positions. Use the source PDF path for rendering, thumbnails and OCR.
- `src/epub_reader.rs` parses EPUB sections and provides shared block layout. `src/fb2.rs` parses FictionBook XML. `src/text_book.rs` handles Markdown, plain text and shared text sections. `src/pdf.rs` uses Core Graphics and PDFKit.
- `src/selection.rs` maps layout coordinates to UTF-8 byte offsets. EPUB table cells share one row-major text buffer. Keep code line numbers outside selectable text.
- `src/library.rs` handles fuzzy file lookup and shared picker input. `src/panel.rs` implements study dialogs. `src/search.rs` builds an in-memory text index.
- `src/study.rs` handles annotations, jumps and split views. `src/notebook.rs` owns Markdown storage and card scheduling.
- `src/chat.rs` owns the per-book sidebar, drafts and streaming updates. `src/chatgpt.rs` handles account access and Responses API requests through the siwc Rust SDK. `src/models.rs` implements model and language choices. `src/translation.rs` owns the translation window.
- `src/shortcuts.rs` defines default keys, contexts and conflict checks. Use the same registry for displayed shortcut labels.
- `src/preferences.rs` draws Settings. `src/settings.rs` stores preferences and per-file positions.

## Implementation

- Keep expensive book parsing, indexing and PDF rendering off the GPUI event thread. Identify the target tab again when a background load completes.
- Keep scroll handles, selection geometry and navigation history specific to each pane. Check highlight offsets against UTF-8 boundaries and the original text.
- Respect PDF copy permissions. Keep books and notes local. Send text to OpenAI only on an explicit chat submission or Translate action. Limit chat context to the question, attached excerpt and bounded history for that book. Send only the selected passage for translation and keep translations out of the chat log. Keep credentials out of settings and Markdown. Avoid logging passage text, personal paths or clipboard content.
- Preserve existing Markdown, reader comments and hand-written sections. Create files only on save. Test storage changes against temporary folders, including two books with the same filename.
- Keep existing settings readable. Add defaults for new fields and preserve unrelated preferences.

## Local verification

Run the smallest relevant test first. Before handing off a reader change, run the applicable checks on macOS.

```sh
cargo fmt --check
cargo test --release --locked
cargo clippy --release --locked --all-targets -- -D warnings
```

The normal packaging command `./script/build_and_run.sh --build-only` writes to `dist` and `~/Applications`. For isolated UI tests, use a temporary install and state directory. Set the notes path explicitly because it is independent of the state directory.

```sh
test_dir="$(mktemp -d)"
printf '{"notes_dir":"%s/notes","directories":[]}\n' "$test_dir" > "$test_dir/settings.json"
BOOK_READER_INSTALL_DIR="$test_dir" ./script/build_and_run.sh --build-only
open -n --env BOOK_READER_STATE_DIR="$test_dir" "$test_dir/Book Reader.app"
```

Use sample files for UI checks. Inspect the rendered result. Check the affected behavior in both EPUB and PDF when it is shared.

- Use the SDK fake provider for chat tests. It needs a local loopback port. Use sample text and a temporary notebook. Verify that a reply goes to the originating book even if the reader switches tabs.
- Change a shortcut, test it immediately, check a conflict and restore the default. Check typing in the sidebar and picker.
- Find a passage outside the current section, select it, copy it and go back.
- Save a note and bookmark, close and reopen the file, and confirm the highlight and saved location.
- Create a card, reveal its answer, grade it and check the due state after reopening.
- Split two tabs, navigate one pane, then move it back. Check the other tab's location. Also compare two chapters of one book.
- Resize the window and contents pane. Check wide tables, numbered code, images and PDF zoom.

Report which checks ran, whether a bundle was installed and any limits on visual verification. Keep generated bundles, build output, personal books and test state out of version control.
