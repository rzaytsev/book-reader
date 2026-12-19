# Changelog

## Unreleased

### PDF reading and navigation

- Scroll continuously between pages and drag across visible pages to select text.
- Double-click text to select a paragraph. Follow internal links and footnotes, then press **⌘[** to return.
- Toggle **Contents** with **⌘⇧1**. Expand embedded chapters or use page previews. When a PDF has no usable outline, the reader looks for chapter headings and falls back to page numbers.
- Search and select text in scanned pages with on-device Apple Vision recognition. PDF copy restrictions still apply.
- Trim PDF margins with **⌘⇧M**. Use **⌘⇧F** to focus on the active reading pane.

### Appearance

- Customize interface and reading colors separately for Light, Sepia and Dark. Reset one color or an entire theme.
- Choose independent font families and sizes for EPUB prose, code blocks and the interface. Preview line spacing for EPUB prose.
- Save appearance changes in `settings.json`. Existing settings retain the previous typography defaults. PDF pages keep their original fonts and layout.

### Performance and maintenance

- Prioritize page rendering during fast scrolling. Pause new text recognition requests until scrolling slows down.
- Update UTF-16 decoding to clear a Clippy warning and add tests for both byte orders and incomplete trailing bytes.

See the [reader guide](README.md) for shortcuts and configuration examples.

## Initial public release

- Added local EPUB and PDF reading, tabs, split views, search, Markdown notes, bookmarks, flashcards, chat and translation.
