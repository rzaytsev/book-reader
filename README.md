# Book Reader

A small macOS reader for local EPUB and PDF files. The interface uses [GPUI](https://github.com/zed-industries/gpui). The EPUB reader follows [Starlex](https://github.com/r2d4/starlex)'s approach of displaying books as chapters with text and image blocks. Core Graphics renders each PDF page at a fixed layout.

## Run locally

Install stable Rust and the macOS Command Line Tools. Run the build script from the project root.

```sh
./script/build_and_run.sh
```

The script builds and installs `~/Applications/Book Reader.app`, then opens it. It also keeps a copy in `dist`. Pass a book path to open it at launch, or use **Open Book** or drag a file onto the window. Set `BOOK_READER_PROFILE=dev` for a faster development build. Use `./script/build_and_run.sh --build-only` to install without launching. Set `BOOK_READER_INSTALL_DIR` to put the bundle in another folder.

## Read

| Shortcut | Action |
| --- | --- |
| ⌘O | Open a book |
| ⌘J | Fuzzy search by file name, folder, or format |
| ⌘, | Open Settings |
| ⌘F | Find text in the active book |
| ⌘D | Bookmark the current position |
| ⌘⇧B | Open the book’s Notebook |
| ⌘⇧G | Ask ChatGPT about the selection or continue the book’s chat |
| ⌘[ / ⌘] | Go back or forward in the current tab |
| ⌘\ | Split the current tab or move the split back to tabs |
| ← / → | Previous or next section or page |
| j / k | Scroll down or up |
| Ctrl+D / Ctrl+U | Scroll one screen down or up |
| ⌘C | Copy selected text |
| ⌘⇧C | Show copy and study actions for the selection |
| ⌘− / ⌘= / ⌘0 | Zoom out, zoom in, or reset |
| ⌘1–⌘9 | Switch to a book tab |
| ⌘W | Close the window and keep the app running |
| ⌘⇧W | Close the current tab or panel |
| ⌘Q | Save the session and quit Book Reader |
| ⌘⇧1 | Show or hide contents |

These are the default shortcuts. In **Settings → Keyboard**, click a shortcut and press the new keys. Escape cancels recording. Changes apply immediately and persist across launches. The app flags conflicts in the same context. Use **Reset** on one row or **Restore Defaults** for all shortcuts. Reader commands, selection menu controls, input field actions, and card review keys have separate entries.

Settings offers Light, Sepia, and Dark themes. The library starts with `~/Downloads` and `~/Documents` and searches their subfolders. In Quick Open, type `fldgd` to find `Field Guide.pdf`. Combine terms in any order, such as `pdf fldgd !draft` to exclude paths containing “draft”. Use ↑ and ↓ to select a result and Return to open it.

The red close button and **⌘W** close the reader window. Click the Dock icon to reopen it. **⌘Q** quits the app. Both reopening and restarting restore the tab order, active book, split panes, window size and each tab’s page or section, scroll position and zoom. Unavailable files are skipped.

Close individual tabs with **×** or **⌘⇧W**. When no tabs remain, choose **History** on the welcome screen to search the 50 most recently used files, newest first. The reader stores file paths and tab positions locally in `session.json` beside your settings. History starts when you first use this version.

Each book opens in a tab. Opening a file that already has a tab brings that tab forward. PDFs open at fit-to-width zoom, and EPUB text reflows as you resize the window or sidebar.

Drag the right edge of the Contents sidebar to resize it. Click the bottom progress bar to jump to an EPUB section or PDF page. Drag to preview the number and release to jump. Press Escape to cancel.

Drag across text to select it. Right-click, click with two fingers on the trackpad, or press ⌘⇧C to open the selection menu. The page stays still while the menu is open. Press Escape or click outside to dismiss it. Use ↑ and ↓ to choose an action and Return to run it. **Copy with Source** adds the title and section or page. **Copy Study Prompt** adds a request for an explanation, a practical example, and a question. This action only copies the prompt to your clipboard. PDF selection requires a text layer and permission to copy.

EPUB tables have bordered cells, shaded headings, and support for merged cells. Scroll horizontally inside wide tables. Copying across cells separates their contents with tabs and rows with newlines.

Reopening a file restores its section or page and scroll offset. EPUBs also restore the text zoom. Settings and reading positions are stored locally under `~/Library/Application Support/Book Reader`.

EPUB rendering supports reflowable prose, headings, lists, emphasis, and common bitmap illustrations. The contents sidebar opens at section boundaries. PDF pages keep their original layout. EPUB publisher CSS, fixed-layout EPUBs, and protected books are outside this version's scope.


## Study a book

Press **⌘F** and type a word or phrase. The reader indexes the book in memory on the first search. Search ignores case and matches across line breaks. Choose a result with ↑ or ↓ and press Return to select the passage. Use **⌘[** to return to your previous position. Results stop at 1,000 matches. Scanned PDFs need a searchable text layer. PDF restrictions on copying also apply to search.

Click an EPUB illustration or double-click a PDF page to inspect it. Use the zoom buttons or keyboard shortcuts. Scroll to pan, then press Escape or click **Done**.

Select an open tab and click **Split tab**. The tab moves to the right pane. Click either pane to direct the keyboard, Contents, and study controls to that book. Selecting another tab replaces the left pane. Click **Move back to tabs** to keep both books open in the tab strip. With one tab open, **Split view** opens a second copy so you can compare two chapters. Each view has its own zoom, scroll position and jump history. The copies share one notebook and one saved position per file.

### Ask ChatGPT

Select text in an EPUB or PDF and press **⌘⇧G** or choose **Ask ChatGPT** from the selection menu. Open the sidebar without a selection to continue a conversation. Each book has one conversation. Both panes of the same book share it.

1. Choose **Continue with ChatGPT** in the sidebar or **Settings → General**. Authorize the reader in your browser when prompted. [Sign in with ChatGPT](https://developers.openai.com/siwc/quickstart) supports eligible Plus and Pro plans. No API key is required. Requests count toward your plan or available credits.
2. Check the attached passage. Click **Remove** to leave it out. Type your question and click **Send** or press Return. Replies appear in the sidebar. Use **Copy** to copy a reply.
3. Open the **Model** dropdown in the sidebar to select a model. In **Settings → General → ChatGPT → Models in chat**, check the models you want in that list. Keep at least one checked. Changes apply immediately and persist across launches. **Manage usage** opens your ChatGPT usage settings. **Sign out** disconnects the account and keeps your local files.

Sending a question shares that question, its attached text, and up to six recent exchanges from this book with OpenAI. Prior exchanges can include earlier excerpts. Opening a book or selecting a passage sends no book text. The reader requests Responses API streaming with `store: false`. Conversations are local to the reader and separate from your ChatGPT website history. The community [siwc Rust SDK](https://crates.io/crates/siwc) uses macOS Keychain to protect credentials.

### Translate a passage

After sign-in, choose **Settings → General → ChatGPT**. Set **Translate to** (Russian by default) and **Translation model**. Choose **Same as chat** to follow the sidebar, or choose any available model, including one hidden from the chat list.

Select a passage in an EPUB or a PDF with selectable text. Right-click and choose **Translate**. This sends only the selected passage and translation instructions to OpenAI. A separate window shows the translation and explains technical terms, idioms and unusual words when relevant. **Copy translation** copies just the translated text. Press Escape or click **Done** to close the window. Translations stay out of the book’s chat history and Markdown files.

### Notes and bookmarks

Choose **Settings → Study notes → Choose Folder**. The default is `~/notes/books`. Changing this setting switches folders and leaves existing files in place. The equivalent setting in `settings.json` is `"notes_dir": "~/notes/books"`.

The reader creates each file on its first save. For a file named `Book Name.epub`, the default paths are as follows.

| File | How to save |
| --- | --- |
| `~/notes/books/book-name/bookmarks.md` | Press ⌘D at the place you want to revisit. |
| `~/notes/books/book-name/notes.md` | Select text, then choose **Highlight** or **Add Note**. Type your note and press Return. |
| `~/notes/books/book-name/chat.md` | Each completed reply saves the question, excerpt and answer. |
| `~/notes/books/book-name/flashcards.md` | Select an answer, choose **Make Flashcard**, and enter a question. |

**Notebook** lists the current book’s entries. Filter by type, note, question or excerpt. Choose a result to jump to the saved location. Highlights and notes mark the original text in the book. The reader checks saved text against the current content before drawing a permanent highlight.

Markdown files contain readable text and HTML comments with location and review data. Keep the comments when editing the files. Close and reopen the book to reload external edits. Files are plain text. Choose a private folder if you read sensitive material. The reader identifies each book by its full path. A second book with the same folder name gets a short path hash suffix. Moving or renaming a book can separate it from its previous notebook.

### Review flashcards

Open **Notebook** and choose **Review due cards** or press ⌘R. New cards are due immediately. Try to answer the question, then press Return to reveal the passage. Press **1** to try again in ten minutes or **2** to record a correct answer. The first correct answer schedules the card for tomorrow. The interval doubles after each successful review up to 180 days. Review times are saved in `flashcards.md`.

## Development

Run `cargo fmt --check`, `cargo test --release --locked` and `cargo clippy --release --locked --all-targets -- -D warnings`. For isolated checks, set `BOOK_READER_STATE_DIR` to a temporary directory and set `notes_dir` inside its `settings.json` to a separate test folder. See [AGENTS.md](AGENTS.md) for the module map and UI checks.
