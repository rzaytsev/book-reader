# Book Reader

A small macOS reader for local EPUB, FB2, FB2.ZIP, Markdown, TXT, PDF, and DjVu files. The interface uses [GPUI](https://github.com/zed-industries/gpui). The EPUB reader follows [Starlex](https://github.com/r2d4/starlex)'s approach of displaying books as chapters with text and image blocks. Core Graphics preserves the original PDF layout. PDFKit provides text and chapter navigation. Apple Vision recognizes scanned text locally.

[What changed](changelog.md) · [Colors and fonts](#colors-and-fonts) · [Library and navigation](#library-and-navigation)

## Run locally

Install stable Rust and the macOS Command Line Tools. Run the build script from the project root.

```sh
./script/build_and_run.sh
```

The script builds and installs `~/Applications/Book Reader.app`, then opens it. It also keeps a copy in `dist`. Pass a book path to open it at launch, or use **Open Book** or drag one or more files from Finder onto the window. Set `BOOK_READER_PROFILE=dev` for a faster development build. Use `./script/build_and_run.sh --build-only` to install without launching. Set `BOOK_READER_INSTALL_DIR` to put the bundle in another folder.

## Read

| Shortcut | Action |
| --- | --- |
| ⌘O | Open one or more books |
| ⌘J | Fuzzy search by file name, folder, or format |
| ⌘, | Open Settings |
| ⌘F | Find text in the active book |
| ⌘D | Bookmark the current position |
| ⌘⇧B | Open the book’s Notebook |
| ⌘⇧G | Ask ChatGPT about the selection or continue the book’s chat |
| ⌘[ / ⌘] | Go back or forward in the current tab |
| ⌘\ | Split the current tab or move the split back to tabs |
| ← / → | Previous or next section or page |
| ↓ / ↑ or j / k | Scroll down or up |
| Ctrl+D / Ctrl+U | Scroll one screen down or up |
| ⌘C | Copy selected text |
| ⌘⇧C | Show copy and study actions for the selection |
| ⌘− / ⌘= / ⌘0 | Zoom out, zoom in, or reset |
| ⌘1–⌘9 | Switch to a book tab |
| ⌘W | Close the window and keep the app running |
| ⌘⇧W | Close the current tab or panel |
| ⌘Q | Save the session and quit Book Reader |
| ⌘⇧1 | Show or hide contents |
| ⌘⇧M | Trim or restore PDF margins |
| ⌘⇧F | Toggle Focus mode |

These are the default shortcuts. In **Settings → Keyboard**, click a shortcut and press the new keys. Escape cancels recording. Changes apply immediately and persist across launches. The app flags conflicts in the same context. Use **Reset** on one row or **Restore Defaults** for all shortcuts. Reader commands, selection menu controls, input field actions, and card review keys have separate entries.

### Colors and fonts

Press **⌘,** to open Settings. In **Colors**, choose Light, Sepia, or Dark and select an element. Drag the RGB sliders or click Hex and type or paste a six-digit color such as `#286A57`. Compare **Saved** with **New**. Click **Apply** or press Return in the hex field to save. Escape cancels hex editing.

Each theme keeps its own colors. A dot marks an override. For example, changing **Panels** updates the toolbar, contents sidebar and code blocks. Override **Contents sidebar** to give it a different color. **Reset color** restores inheritance. **Reset theme** removes the overrides for the selected theme. The editor uses the built-in palette so you can recover from a low-contrast combination.

In **Fonts**, choose **Books**, **Interface**, or **Code**. Type to filter installed font families. Click a family or press Return to use the first match. Escape clears the filter. Changes apply immediately across themes. **Reset font** restores Georgia for reflowable text, the macOS system font for controls, or Menlo for code blocks. PDF pages keep their original fonts and colors. You can change the surrounding canvas, selection, highlights and link hover colors.

Use **−** and **+** to set each base size separately. Click the displayed value to restore its default. In **Books**, use **Line spacing** to change the distance between lines of reflowable text. Code blocks keep their own line spacing. Book zoom scales both prose and code without changing these settings. Use zoom to resize PDF pages.

| Setting | Default | Range |
| --- | --- | --- |
| Books | 19 px | 12–32 px |
| Code | 15 px | 10–28 px |
| Interface | 13 px | 11–17 px |
| Line spacing | 1.6× | 1.1–2.2× |

Font families, sizes and line spacing apply across all themes. For example, set **Books** to 21 px and **Line spacing** to 1.8×. Leave **Code** at 15 px and **Interface** at 13 px. Press **⌘0** in the reader to see these sizes at 100% zoom. **Reset font** changes only the font family.

Click **Show settings.json** in **Colors** or **Fonts** to reveal the config file in Finder. The app saves the active theme, color overrides for each theme, and font choices in `~/Library/Application Support/Book Reader/settings.json`. To edit the file directly, quit the app first. Merge the fields you need into the existing file. For example, these settings customize the Light theme and choose three font families.

```json
{
  "theme": "light",
  "theme_colors": {
    "light": { "sidebar": "#EAF1FF", "heading": "#243E78", "accent": "#204DA1" }
  },
  "book_font": "Palatino",
  "interface_font": "Avenir",
  "code_font": "Courier New",
  "book_font_size": 21,
  "book_line_spacing": 1.8,
  "interface_font_size": 14,
  "code_font_size": 16
}
```

The [palette](src/settings.rs) lists all color keys under `palette! { self;`. Omit a key to use its default.

### Library and navigation

The library starts with `~/Downloads` and `~/Documents` and searches their subfolders. In Quick Open, type `fldgd` to find `Field Guide.pdf`. Combine terms in any order, such as `pdf fldgd !draft` to exclude paths containing “draft”. Use ↑ and ↓ to select a result and Return to open it.

The red close button and **⌘W** close the reader window. Click the Dock icon to reopen it. **⌘Q** quits the app. Both reopening and restarting restore the tab order, active book, split panes, window size and each tab’s page or section, scroll position and zoom. Unavailable files are skipped.

Close individual tabs with **×** or **⌘⇧W**. When no tabs remain, choose **History** on the welcome screen to search the 50 most recently used files, newest first. The reader stores file paths and tab positions locally in `session.json` beside your settings. History starts when you first use this version.

Each book opens in a tab. Drag a tab left or right by its title or icon. The other tabs move aside as you drag. To move the window, drag the title bar above the tabs. Opening a file that already has a tab brings that tab forward. PDF and DjVu pages fit the window width when opened. Text in EPUB, FB2, Markdown and TXT files reflows as you resize the window or sidebar.

PDF and DjVu pages scroll continuously. You can see the bottom of one page and the top of the next at the same time. In reflowable books, scroll down at the bottom of a section to continue at the top of the next one. Scroll up at the top to return to the bottom of the previous one. This works with the mouse wheel, trackpad, ↑ and ↓, j and k, and screen scrolling shortcuts.

Click **Contents** beside **Library** or press **⌘⇧1** to show or hide the sidebar. It lists sections in reflowable books or the PDF’s embedded chapters and subsections. Click a title to jump to its destination. Use the arrows to fold or expand chapters. **Previews** shows clickable page thumbnails. If a PDF has no usable bookmarks, Book Reader looks for headings in the background. **Detected** identifies estimated chapters. If it finds fewer than two distinct headings, the page list stays available. Drag the right edge to resize it. In narrow split or chat views, Contents opens over the book. Click the bottom progress bar to jump to a section or page. Drag to preview the number and release to jump. Press Escape to cancel.

Drag across text to select it. Right-click, click with two fingers on the trackpad, or press ⌘⇧C to open the selection menu. The page stays still while the menu is open. Press Escape or click outside to dismiss it. Use ↑ and ↓ to choose an action and Return to run it. **Copy with Source** adds the title and section or page. **Copy Study Prompt** adds a request for an explanation, a practical example, and a question. This action only copies the prompt to your clipboard. You can drag between visible PDF pages in either direction. PDF selection requires permission to copy.

EPUB tables have bordered cells, shaded headings, and support for merged cells. Scroll horizontally inside wide tables. Copying across cells separates their contents with tabs and rows with newlines.

Reopening a file restores its section or page and scroll offset. Reflowable books also restore the text zoom. Settings and reading positions are stored locally under `~/Library/Application Support/Book Reader`.

### Supported formats

Plain FictionBook 2 (`.fb2`) files support nested sections, poems, emphasis, and embedded bitmap images. Open a `.fb2.zip` archive directly if it contains one FB2 book up to 256 MiB uncompressed.

Markdown (`.md`, `.markdown`) uses headings outside lists and quotes for navigation. It supports lists, tables, emphasis and fenced code. Image references show alternate text. Raw HTML appears as text. Plain text (`.txt`) treats each nonblank line as a paragraph. Save both formats as UTF-8.

DjVu (`.djvu`, `.djv`) requires DjVuLibre. Install it with `brew install djvulibre`. Each open converts the whole book locally to a temporary PDF, so large books need time and free disk space. Pages are rasterized at up to 2400 pixels per side. Text search relies on local OCR. Notes and positions use the original file path.

EPUB rendering supports reflowable prose, headings, lists, emphasis, and common bitmap illustrations. The contents sidebar opens at section boundaries. PDF pages keep their original layout. EPUB publisher CSS, fixed-layout EPUBs, and protected books are outside this version's scope.


## Study a book

Press **⌘F** and type a word or phrase. The reader indexes the book in memory on the first search. Search ignores case and matches across line breaks. Choose a result with ↑ or ↓ and press Return to select the passage. Use **⌘[** to return to your previous position. Results stop at 1,000 matches. Book Reader uses Apple Vision on this Mac to recognize image-only pages. Recognition starts when you view a page, scan for chapters or search the document. During fast scrolling, Book Reader gives page images priority and pauses new recognition requests. Recognition resumes 200 ms after fast scrolling ends. The first run and long scans can take time. Recognized text and its position may contain errors. PDF restrictions on copying also apply to search.

Double-click PDF text to select a paragraph on that page. Book Reader estimates paragraph boundaries from spacing, indentation and column breaks. Click an internal link or linked footnote to follow it. Press **⌘[** to return.

**Trim PDF Margins** (⌘⇧M) removes clear margins while preserving page proportions. It applies to the current view and leaves the original PDF intact. **Focus Mode** (⌘⇧F) shows only the active reading pane. Press Escape to return. You can also find both commands in **View**.

Click an EPUB or FB2 illustration to inspect it. Use the zoom buttons or keyboard shortcuts. Scroll to pan, then press Escape or click **Done**.

Select an open tab and click **Split tab**. The tab moves to the right pane. Click either pane to direct the keyboard, Contents, and study controls to that book. Selecting another tab replaces the left pane. Click **Move back to tabs** to keep both books open in the tab strip. With one tab open, **Split view** opens a second copy so you can compare two chapters. Each view has its own zoom, scroll position and jump history. The copies share one notebook and one saved position per file.

### Ask ChatGPT

Select text in a book and press **⌘⇧G** or choose **Ask ChatGPT** from the selection menu. Open the sidebar without a selection to continue a conversation. Each book has one conversation. Both panes of the same book share it.

1. Choose **Continue with ChatGPT** in the sidebar or **Settings → General**. Authorize the reader in your browser when prompted. [Sign in with ChatGPT](https://developers.openai.com/siwc/quickstart) supports eligible Plus and Pro plans. No API key is required. Requests count toward your plan or available credits.
2. Check the attached passage. Click **Remove** to leave it out. Type your question and click **Send** or press Return. Replies appear in the sidebar. Use **Copy** to copy a reply.
3. Open the **Model** dropdown in the sidebar to select a model. In **Settings → General → ChatGPT → Models in chat**, check the models you want in that list. Keep at least one checked. Changes apply immediately and persist across launches. **Manage usage** opens your ChatGPT usage settings. **Sign out** disconnects the account and keeps your local files.

Sending a question shares that question, its attached text, and up to six recent exchanges from this book with OpenAI. Prior exchanges can include earlier excerpts. Opening a book or selecting a passage sends no book text. The reader requests Responses API streaming with `store: false`. Conversations are local to the reader and separate from your ChatGPT website history. The community [siwc Rust SDK](https://crates.io/crates/siwc) uses macOS Keychain to protect credentials.

### Translate a passage

After sign-in, choose **Settings → General → ChatGPT**. Set **Translate to** (Russian by default) and **Translation model**. Choose **Same as chat** to follow the sidebar, or choose any available model, including one hidden from the chat list.

Select a passage in a book with selectable text. Right-click and choose **Translate**. This sends only the selected passage and translation instructions to OpenAI. A separate window shows the translation and explains technical terms, idioms and unusual words when relevant. **Copy translation** copies just the translated text. Press Escape or click **Done** to close the window. Translations stay out of the book’s chat history and Markdown files.

### Notes and bookmarks

Choose **Settings → Study notes → Choose Folder**. The default is `~/notes/books`. Changing this setting switches folders and leaves existing files in place. The equivalent setting in `settings.json` is `"notes_dir": "~/notes/books"`.

The reader creates each file on its first save. For a file named `Book Name.epub`, the default paths are as follows.

| File | How to save |
| --- | --- |
| `~/notes/books/book-name/bookmarks.md` | Press ⌘D at the place you want to revisit. |
| `~/notes/books/book-name/notes.md` | Select text, then choose **Highlight** or **Add Note**. Type your note and press Return. |
| `~/notes/books/book-name/chat.md` | Each completed reply saves the question, excerpt and answer. |
| `~/notes/books/book-name/flashcards.md` | Select an answer, choose **Make Flashcard**, and enter a question. |

**Bookmarked** means this section or page has at least one bookmark. Click the button or press ⌘D to save your current position. Saving the same position again leaves the bookmark in place. You can save several positions in one section.

**Notebook** lists the current book’s entries. Filter by type, note, question or excerpt. Choose a result to jump to the saved location. Highlights and notes mark the original text in the book. The reader checks saved text against the current content before drawing a permanent highlight.

Markdown files contain readable text and HTML comments with location and review data. Keep the comments when editing the files. Close and reopen the book to reload external edits. Files are plain text. Choose a private folder if you read sensitive material. The reader identifies each book by its full path. A second book with the same folder name gets a short path hash suffix. Moving or renaming a book can separate it from its previous notebook.

### Review flashcards

Open **Notebook** and choose **Review due cards** or press ⌘R. New cards are due immediately. Try to answer the question, then press Return to reveal the passage. Press **1** to try again in ten minutes or **2** to record a correct answer. The first correct answer schedules the card for tomorrow. The interval doubles after each successful review up to 180 days. Review times are saved in `flashcards.md`.

## Development

The build script compiles `src/vision.m` with the macOS SDK and links the Vision framework. The chat tests use a local loopback port.

Run `cargo fmt --check`, `cargo test --release --locked` and `cargo clippy --release --locked --all-targets -- -D warnings`. For isolated checks, set `BOOK_READER_STATE_DIR` to a temporary directory and set `notes_dir` inside its `settings.json` to a separate test folder. See [AGENTS.md](AGENTS.md) for the module map and UI checks.
