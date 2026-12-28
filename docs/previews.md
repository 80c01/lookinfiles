# Previews

LookinFiles's value is the preview panel: select a file and see its content at
once, looking as close as possible to what the application made for that
format would show. This page lists what is previewed, then gives the rules
every preview follows, the coverage today, and the checklist for adding a
format.

## What the preview panel shows

- Text and source code with syntax highlighting (GtkSourceView, Dark+ colours),
  line numbers and the column line (Preferences) for source code.
- Markdown rendered like VS Code's preview: headings, lists, task lists
  (including in-progress `[/]` / `[-]` tasks), tables, quotes, GitHub alerts,
  highlighted code blocks and images (`![alt](path "title")`, `<img>`,
  badges in links, `file:` URIs; remote pictures are never fetched).
- HTML and interactive Org-mode (folding, TODO cycling, checkboxes, links).
- A tagbar of the headings beside Markdown, HTML, Org, Word (`.docx`,
  `.doc`, `.rtf`: Heading N styles and outline levels; in their text view),
  OpenDocument and EPUB
  previews, the bookmarks of PDF documents, and the symbols of source code
  (built-in scanner: C family, Python, Shell, JavaScript / TypeScript, Go,
  Rust, Lua, Ruby, Makefile) (`o` or `Ctrl+K Ctrl+O`).
- Images (shown at once when arrowing through photos: the neighbours are decoded ahead; EXIF orientation, camera, exposure, date and GPS details, zoom with
  `+` / `-` / `0` or `Ctrl+wheel`), PDF documents (poppler), PostScript, TeX DVI and DjVu (converted to PDF), video and audio
  with player controls.
- Office documents, read without any external tool: Word `.docx` and
  `.doc` (97-2003) and OpenDocument text (`.odt`) drawn page by page like
  their print layout (`doc_pages`: the page size and margins of the first
  section or master page, header and footer on every page, paragraphs
  split across pages, table rows kept whole, pictures inline; zoom with
  `+` / `-`; the first 20 pages drawn, fewer when zoomed), `m` showing
  their text: Word as Word shows it (fonts, sizes, colours, highlights,
  alignment, indents, spacing, list labels, tables as grids, pictures (not
  in `.doc`), page breaks, header and footer; colours adjusted to stay
  readable on the theme; Word 6 / 95: the text); OpenDocument text (`.odt`)
  with headings, styles, lists, tables, links and images;
  spreadsheets (`.xlsx`, `.ods`, `.xls` from Excel 97-2003 or 5.0 / 95) as
  grids with column letters, number, date and percent formats; presentations:
  `.pptx` and `.ppt` / `.pps` drawn slide by slide like PowerPoint
  (shapes, fills, pictures, tables, text styles from the layout, master and
  theme; speaker notes below; the first 20 slides drawn, the others listed:
  **Load Whole File** draws them all), `.odp` drawn the
  same way like Impress (master page shapes and background, custom shapes,
  paths, opacity, shadows, repeated bitmaps, lists and tables from the
  styles); RTF. Line spacing, columns, floating positions, page number
  fields and the column widths of tables are not reproduced (tables fill
  the text column); long documents stop after 256 KB of text. Other OLE2
  compound files (`.msi`, `.vsd`, Works...) show their properties (title,
  author, dates, counts) and streams.
- Mail messages (`.eml`, `.emlx`, or any file starting with mail headers):
  the headers, the text with quotes and signature dimmed (or the HTML body
  with its inline images; remote content is never fetched), forwarded
  messages and the attachments; encoded headers and charsets decoded.
  Mailboxes (Thunderbird `Inbox` and other mbox files, `.mbox`, `.mbx`) as a
  list of messages, opened one by one with `PgDn` / `PgUp`; only the
  beginning and the end of very large ones are read. Maildir and MH folders
  show their newest messages (date, sender, subject, read / unread / replied)
  instead of the `cur` / `new` / `tmp` listing. Outlook messages (`.msg`)
  are shown the same way (text, HTML or RTF body, attachments), and so are
  the `winmail.dat` (TNEF) attachments Outlook adds to mails. Outlook data
  files (`.pst`, `.ost`) and Outlook Express folders (`.dbx`) show a card
  with their format, size and encryption.
- Comic books (`.cbz`, `.cbr`, `.cb7`, `.cbt`), a page at a time: `PgDn` /
  `PgUp` turn the pages, `+` / `-` zoom, `m` lists the files of the archive.
- EPUB books (cover, metadata, contents, first chapters) and Jupyter
  notebooks (Markdown cells with their attached pictures, highlighted code, text, image, formula,
  Markdown and HTML outputs: a pandas DataFrame as a table, at most 60 rows; an output that
  runs scripts, Plotly or widgets, as its plain text).
- Data and text formats: CSV / TSV as aligned tables, JSON (also minified,
  JSONC and JSON Lines) as a tree of keys and values in two columns
  (`data_tree`: the key indented after a ▾ / ▸ twisty, the value coloured
  by its type, objects and arrays with their count; `m` shows it
  pretty-printed and coloured instead), its objects and arrays folded with
  `Tab` / `Shift+Tab` or a click on a twisty (long documents open folded below the
  deepest level that fits; the line of the cursor and the block `Tab` folds
  from it are highlighted), its outer keys in the tagbar, the path of the
  value at the cursor in the preview bar (`y` copies it); a file larger
  than `PREVIEW_BYTES` is shown up to the cut; XML the same way (a tree of
  attributes `@id`, elements `entry[2]`, `#text`, `#cdata` and `#comment`,
  an element holding only a text shown as a value; `m`: the indented text
  with comments, CDATA, processing instructions and the DOCTYPE; elements
  folded, paths such as `/feed/entry[2]` and `/feed/entry[2]/@id`; tags
  that do not match shown as text);
  TOML as a tree too (a table holding the tables under it, an array of
  tables its entries; `m`: as written, with its comments), its tables
  folded with the tables under them (paths such as `servers.alpha.ip`,
  `plugins[1].name`; a file with a line that is not TOML, such as an INI
  file, shown as text); YAML as a tree too (`m`: as written, with its
  comments; mappings and sequences under a key or item fold, paths such as
  `jobs.build.steps[1].run`, several documents numbered `[0]`, `[1]`...;
  a subset is read: tabs in indentation and complex `?` keys make it plain
  text), diffs and patches with a
  per-file summary, logs coloured by level and shown from their end, manual
  pages formatted like `man` (gzipped ones too), calendars (`.ics`), contacts
  (`.vcf`) and `.desktop` entries as cards.
- Subtitles (SubRip `.srt`, WebVTT `.vtt`, SubStation `.ass` / `.ssa`) as a
  table: when each starts, how long it stays, its text without the styles.
- Apache Parquet files (`.parquet`, or any file starting with `PAR1`): the
  first 100 rows as a table, like a data viewer shows them (dates,
  timestamps, decimals, UUIDs and lists as their values; nulls named),
  then the schema (type, repetition, encodings, compression and size of
  each column), the row groups and the key / value metadata. Only the
  footer and the first pages of each column are read; Snappy, GZIP, LZ4
  and ZSTD (with libzstd) pages, PLAIN, dictionary, RLE, `DELTA_*` and
  `BYTE_STREAM_SPLIT` values. A column that cannot be decoded (Brotli or
  LZO pages, a damaged page) says so below the table; an encrypted footer
  is only named.
- NumPy arrays (`.npy`) and their archives (`.npz`): type, shape and the
  first 100 rows and 20 columns; of an array of more dimensions, its first
  table.
- Weights of machine learning models (`.safetensors`, `.gguf`): number of
  parameters, types, metadata and the list of the tensors with their shapes.
  Only the header is read, whatever the size of the file.
- Binary property lists (`.plist` of macOS and iOS) as a tree of keys and
  values, folded like the JSON one.
- Windows shortcuts (`.lnk`): the file they open, its arguments, the folder
  it starts in.
- Bibliographies (BibTeX `.bib`) as a table: key, type, authors, year, title
  and where it was published; it sorts and filters like the CSV one.
- Playlists (`.m3u`, `.m3u8`, `.pls`) as a table: title, duration, file or
  address, and how long they last.
- Tracks and places (GPX, KML, KMZ, GeoJSON) drawn to scale with the profile
  of the heights: length, climb, start, duration, average speed, list of the
  places. No map is fetched. `m` shows the XML or JSON tree.
- reStructuredText and AsciiDoc, turned into Markdown then rendered as it is:
  titles, lists, tables, code, notes, links, pictures, substitutions and
  attributes. Included files and generated parts (tables of contents, autodoc)
  are not read.
- Pictures made of layers (Photoshop, Krita, OpenRaster): the flattened picture
  that the program saved, the dimensions, the list of the layers. iWork
  documents: the preview saved in them. `m` lists the archive, or the bytes.
- Recordings of a browser's network (`.har`) as a table: method, status, type,
  bytes, time, address; it sorts and filters like the CSV one. `m` shows the
  JSON tree.
- Packages (Debian, RPM, Python wheels, Android): name, version, summary,
  license, dependencies or permissions, above the list of their files.
- FictionBook and Kindle e-books, turned into HTML as the EPUB ones are: cover,
  chapters, pictures. A book protected by DRM shows its title only.
- Avro files: the number of records, the first 100, the schema, the metadata.
- Arrow and Feather files: the number of rows, the first 100, the schema, the
  metadata. Of a large file, only the parts that hold these rows are read.
- ORC files: the number of rows, the first 100, the schema, the metadata.
- HDF5 files (also NetCDF 4 and MATLAB 7.3): the tree of the groups and of the
  datasets with their type, shape, compression and first values (not of those
  stored in blocks), the attributes.
- Windows drawings (EMF, WMF), turned into SVG: `+` / `-` zoom them. The ones
  inside documents are drawn too.
- Archives (`.zip`, `.jar`, `.tar`, `.tar.gz`, `.a`, `.deb`...) listed with sizes and
  dates; a gzipped file shows its content. Certificates and keys (PEM, DER):
  subject, issuer, validity, alternative names, key, fingerprints (private
  keys are only named). Fonts: names, details and samples in the font.
- Directory overview: totals, file types, branch and git changes, then each entry with
  its icon, size, date and git status, in the explorer's sort order, and the
  folder's README rendered below (one level read in the background, never
  recursively); a **Disk Usage** button in the top right corner opens
  the Disk Usage tab, which reads the whole tree.
- Canvas notes drawn exactly as their Canvas tab shows them (the same block
  widgets, read-only, at 100 %; `Ctrl+wheel` zooms, a middle-button drag
  moves the view); an empty or unreadable page falls back to its text
  summary.
- Summaries of notebooks, bookmark folders and machines.
- A **Git** tab with the uncommitted changes (staged, not staged, untracked,
  each file's patch) and the repository history with each commit's diff,
  and a **Search** tab with the results of a search in files (`Ctrl+Shift+F`).
- Git change bars in the text preview and the editor, as in VS Code: lines
  added (green), modified (blue) or deleted (red marker) since the last commit;
  the editor updates them while typing. The minimap shows them along its
  left edge.
- A minimap that mirrors the displayed layout and scrolls the view (click,
  drag or mouse wheel). As in VS Code, a long file keeps a readable scale and
  the minimap scrolls along with the view.
- File types are detected from the content (an image or a `#!` script without
  extension, TypeScript `.ts` that is not a video); unknown binary files show a
  hex dump (offsets, bytes and an ASCII column) of their first 64 KB.
- Executables, shared libraries and object files (ELF) show their
  architecture, type, interpreter, linked libraries, soname, build ID,
  whether they are stripped, and their exported symbols; `m` shows the hex
  dump instead. Only the headers are read, even for a large library.
  Windows programs and libraries (PE: `.exe`, `.dll`, `.sys`...) show their
  architecture, version details, whether they are signed, the libraries they
  import and the functions they export; macOS ones (Mach-O, universal files
  too) their architectures, the system they need, libraries and symbols.
- A preview shown again (the file saved or changed on disk, `m`, an Org
  fold) stays on the line it showed; the preview of a file open in an
  editor follows the editor's cursor (`preview_sync.rs`), Markdown and Org
  mapping each source line to where it is rendered.
- `m` switches between the rendered and the raw view (text, or the hex dump
  of binary formats). Text files over 512 KB show their first 64 KB, and the
  next parts load as you scroll down (up to 8 MB); the **Load Whole File**
  bar above a partial preview reads the file to the end (asking first above
  64 MB); it also extracts all the text of a PDF in text mode and draws
  every slide of a presentation past its first 20, asking first above 100
  pages or slides (PostScript, DVI and DjVu keep their first 20 pages). The encoding is detected
  (UTF-8, UTF-16, Windows-1252) and shown in the preview bar.
- The explorer highlights a new selection before its preview is built (the
  preview starts after the explorer's next frame; rows passed over with a
  held key are not previewed). A preview not ready after 150 ms dims the
  previous one under a **Rendering…** notice with the file name
  (`preview_busy.rs`). A display expected to freeze the window for over
  100 ms (Markdown, HTML and Org are rendered into the buffer on the UI
  thread; the cost per KB of each kind of display is learnt from the
  previous ones, timed up to their frame on screen, layout included) shows the notice first and starts once it is on screen.

## Which tab is in front

The Preview tab shares its notebook with editor tabs (docked mode), Git,
Disk Usage, Deep Search, System Monitor, search results, references and help. One rule
decides which page is shown, by the **cause** of the selection, never by the
file or by the page in front:

1. **The user selects a row** in the explorer (click, keys, search jump,
   bookmark, notes...) or **clicks the row already selected**: the Preview
   tab comes in front, whatever page was shown, editor tab of that very
   file included.
2. **A refresh selects a row again** (saving, a directory rescan, the file
   system watcher, `AppEvent::PreviewStale`, the explorer getting the focus
   back, a workspace switch): the page in front stays. Such code paths must
   say so: block the selection handler (`Explorer::block_selection()`),
   use `reveal_row_quietly()`, or re-render through `viewer_reload_preview()`
   (which sets `reloading_selection`); a workspace switch puts its own page
   back after selecting.
3. **Opening is explicit**: a double click or Enter opens the editor tab
   (focused); a video opens its own tab; the file picker shows the preview.
4. **A Deep Search result** moved to while the Deep Search tab is out of
   the preview notebook (beside the preview) is previewed like a selected
   row, the Preview tab in front (`AppEvent::PreviewPath`,
   `preview_show_path()`); in the preview
   notebook, only `Space` previews it. The explorer keeps its selection,
   shown again when it gets the focus.

The rule lives in one place, `bring_preview_forward()` in `viewer.rs` (the
click on the selected row goes through `viewer_show_preview_page()`). Do not
add exceptions based on the file or the page shown: if the preview comes in
front when it should not, the selection was a refresh that does not say so
(rule 2).

## Rules every preview follows

1. **In a blink.** Something useful is on screen within **50 ms** of the
   selection for files up to `PREVIEW_BYTES`, and within **150 ms** for
   rendered formats (PDF page, image, office document). Heavier work fills
   in afterwards; it never delays the first paint. `make bench-preview`
   checks these budgets.
2. **Never block the UI thread.** Reading, parsing and decoding run in a
   `GTask` worker using `app.preview.cancellable`; moving to another row
   cancels it. The UI thread only builds widgets from a finished result.
3. **Bounded.** Never read a whole huge file: a byte limit per format
   (`PREVIEW_BYTES` for text), a row limit for tables, an entry limit for
   archives, a page limit for documents. When a limit is hit, say so in the
   preview ("first 1,000 of 48,210 rows").
4. **Content first, name second.** The kind comes from `file_kind_detect()`
   (magic numbers), the extension only breaks ties. A `.txt` that is a ZIP
   is previewed as a ZIP; a file without extension still gets its preview.
5. **Native fidelity, raw on demand.** The default view looks like the
   native tool (spreadsheet grid for CSV, page for PDF, rendered Markdown).
   `m` always toggles to the raw / text view.
6. **Always a fallback.** A parser that fails falls back to the next level
   down (see the fidelity ladder), never to an empty pane or an error only.
7. **No new hard dependency.** GTK / GLib / GIO only; anything else is an
   optional `pkg-config` dependency (`HAVE_*`, like poppler and VTE) with a
   working fallback when absent.
8. **Testable without a display.** Each format's parser is a layer 1
   foundation module with unit tests and fixtures; the widget part stays
   thin.

### Fidelity ladder

Each format is rated by the best level it reaches. The goal is to raise
every common format to L3 and never leave one below L1.

| Level | Shows | Example |
|-------|-------|---------|
| L0 | Hex dump | unknown binary |
| L1 | Summary: type, size, key metadata | ELF header, certificate fields |
| L2 | Structured content: text, table, tree, outline | archive listing, `.docx` as text |
| L3 | Rendered like the native tool | Markdown, PDF page, image, CSV grid |

## How it is built

- **Registry**: `preview_formats` (layer 1) has one builder per `FileKind`;
  each builds a `PreviewDoc` (`preview_doc`: styled text, spans, images) in
  the worker thread, shown by `preview_doc_view` (layer 2). The viewer has
  no format-specific branch.
- **Tagbar**: `preview_tagbar` lists the headings of the rendered buffer,
  read from its heading tags (`md_h*`, `html_h*`, `org_h*`, `pd_h*`,
  `pd_outline_h*`: `code_outline_heading_tag_level()`) after each render. A
  format gets it by tagging its headings: `<h1>`..`<h6>` in HTML output,
  `PREVIEW_STYLE_HEADING1..3` in a `PreviewDoc`, or
  `PREVIEW_STYLE_OUTLINE1..6` (no look of its own; `DocPara.outline` in
  `doc_writer`) when the document's fonts already show the heading. Never a
  branch of its own. Headings that are not in the text are handed over with
  `Preview::tagbar_set_outline()`, tied to the preview's cancellable: the PDF
  bookmarks (poppler outline, at most 2000), each on the line of its page
  badge, only for the pages shown (the first 20 rendered pages, the pages
  extracted in the text view), read after the first pages are shown; the symbols of source code from `preview_symbols`
  (the built-in scanner in a worker, never a language server: previews
  change too often to start one). Only the
  rendered part is listed (`PREVIEW_BYTES` for long text files: the chunks
  loaded on scroll are not scanned).
- **Shared building blocks**: the summary card (`preview_doc_title()`,
  `preview_doc_field()`...) and text tables (`PreviewTable`: aligned
  columns, numbers right-aligned, zebra rows, row numbers).
- **Text instead of widgets**: tables, cards and listings are styled text in
  the same text view as everything else, not `GtkColumnView` or tree
  widgets. Search (`/`, `n`), selection, copy and the minimap keep working
  in every format, and the parsers are unit-tested on plain data.
- **Tables that sort and filter** (`preview_table`; CSV, spreadsheets, SQLite):
  still styled text. The builder marks its table with
  `DocTable::set_sortable()` (its header cells go in `PreviewDoc.columns`) and
  applies `PreviewInput.table` (a `TableView`: column, direction, filter) to
  every row before it keeps the first 1,000 (`table_order`); a change builds
  the document again in the worker. A file with several tables shows them all, or the one of `TableView.sheet`,
  and names them with `DocWriter::set_sheets()`: the bar lists them. The
  filter is for all of them, `TableView.sorts` has the order of each.
- **Own parsers where they give more**: certificates use an own DER / X.509
  parser (more details, no TLS backend needed); media details come from
  `media_tags` (ID3, FLAC, Ogg, MP4, WAV), not GStreamer.
- **Tools**: fixtures in `tests/fixtures/preview/`; `make bench-preview`
  (latency); `make preview-coverage DIR=...` (share of files per level);
  one `shot` per format in `tests/ui/formats.sh` (part of `make ui-shots`);
  `LOOKIN_DEBUG_PREVIEW=1` prints the time from selection to display
  (`LOOKIN_PROFILE`, docs/performance.md, also does).

## Coverage (updated 2026-11-20)

| Format | Level | Module |
|--------|-------|--------|
| Text and source code (syntax colours, line numbers, git bars, column line; UTF-16 / Windows-1252 detected; large files load on scroll) | L3 | `viewer`, `text_style`, `text_encoding`, `text_chunks` |
| Markdown (TeX formulas rendered; Mermaid blocks labelled as source) | L3 | `markdown`, `tex_math`, `math_paintable` |
| HTML | L3 | `html` |
| Org | L3 | `orgmode` |
| Images: zoom, EXIF details and orientation, animated GIF and WebP (also inside Markdown, HTML and Org), RAW embedded previews | L3 | `image_preview`, `image_decode`, `image_prefetch`, `jpeg_decode`, `exif`, `animation`, `inline_animation`, `gif_decoder`, `webp_decoder` |
| PDF (poppler, optional): every page has its place at once, those around the view are rendered as it scrolls (one job at a time in a worker; the pictures kept take 96 MB at most, the farthest dropped), PgDn / PgUp, go to page, zoom, search and text selection on the pages (none on a scanned document); text mode: `PREVIEW_BYTES` of extracted text, or all of it | L3 | `pdf`, `pdf_pages`, `pdf_find`, `pdf_select`, `preview_full` |
| PostScript `.ps` / `.eps`, TeX `.dvi`: first 20 pages converted to PDF by Ghostscript (and `dvips`) into the user cache, then shown as a PDF; `m` shows the PostScript source. Without the tools: a message | L3 | `pdf`, `ps_convert` |
| Scanned books `.djvu`: first 20 pages converted to PDF by `ddjvu` (DjVuLibre), then shown as a PDF; `m` shows their text (`djvutxt`) | L3 | `pdf`, `ps_convert` |
| Video / audio: tags, cover art, codecs, duration | L3 | `video`, `audio`, `media_tags` |
| Video: audio track and subtitle choice, subtitle files, subtitles drawn over the picture | L3 | `media_player`, `track_menu`, `media_tracks`, `subtitle_cues` |
| CSV / TSV: sorted by a click on a header, filtered by the bar above (the first 50 MB of a local file, the part read of a remote one) | L3 | `csv`, `table_order`, `preview_table` |
| JSON, JSONC, JSON Lines: folding, outer keys in the tagbar, path at the cursor, large files shown up to the cut | L3 | `json_view`, `preview_folding`, `preview_location` |
| XML (`.xml`, `.xsd`, `.csproj`, `.plist`, `.rss`... or an XML declaration): the same | L3 | `xml_view`, `preview_folding`, `preview_location` |
| TOML (`.toml`, `Cargo.lock`, `poetry.lock`, `uv.lock`, `Pipfile`): as written, tables and multi-line arrays folding, headers in the tagbar | L3 | `toml_view`, `text_outline`, `preview_folding`, `preview_location` |
| YAML (`.yaml`, `.yml`, `.cff`, `.clang-format`... or a `%YAML` directive): as written, mappings and sequences folding, keys in the tagbar | L3 | `yaml_view`, `text_outline`, `preview_folding`, `preview_location` |
| Subtitles `.srt`, `.vtt`, `.ass`, `.ssa`: table of start, duration and text | L3 | `subtitle_view` |
| Binary property lists `.plist`: tree, folding, path at the cursor | L3 | `plist_view`, `data_tree`, `preview_folding` |
| Windows shortcuts `.lnk`: target, arguments, folder | L2 | `shortcut_info` |
| Bibliographies `.bib`: references sorted and filtered as a spreadsheet | L3 | `bibtex_view`, `table_order`, `preview_table` |
| Playlists `.m3u`, `.m3u8`, `.pls`: titles, durations, files | L3 | `playlist_view` |
| Tracks `.gpx`, `.kml`, `.kmz`, `.geojson`: drawn to scale, height profile, figures, places; no map behind | L3 | `geo_track`, `track_view` |
| reStructuredText `.rst`, AsciiDoc `.adoc`: rendered as Markdown; included files named, not read | L3 | `light_markup`, `rst`, `asciidoc` |
| Photoshop `.psd`, Krita `.kra`, OpenRaster `.ora`: flattened picture, layers; iWork: the preview saved in it | L2 | `layered`, `picture_pixels` |
| Network recordings `.har`: requests sorted and filtered as a spreadsheet | L3 | `har_view`, `table_order` |
| Packages `.deb`, `.rpm`, `.whl`, `.apk`: name, version, dependencies, permissions, then the files | L3 | `package_info`, `archive_listing` |
| E-books `.fb2`, `.fbz`, `.mobi`, `.azw`, `.azw3`: text, titles, pictures; a protected one: its title | L3 | `fb2`, `mobi`, `html` |
| Apache Avro `.avro`: first records, schema, metadata (deflate, snappy, zstd) | L3 | `avro_view`, `data_table` |
| Apache Arrow `.arrow`, Feather `.feather`, streams `.arrows`: first rows, schema, metadata (LZ4, zstd); not the first version of Feather | L3 | `arrow_view`, `data_table` |
| Apache ORC `.orc`: first rows, schema, metadata (zlib, snappy, LZ4, zstd; not LZO) | L3 | `orc_view`, `orc_streams`, `data_table` |
| HDF5 `.h5`, `.hdf5`, NetCDF 4, MATLAB 7.3: groups, datasets, attributes, first values of the datasets that are not in blocks | L2 | `hdf5_view`, `hdf5_file` |
| Windows drawings `.emf`, `.wmf`, alone or in a document: lines, shapes, texts, bitmaps (not those of EMF+ alone) | L2 | `metafile`, `metafile_canvas` |
| Graphviz diagrams `.gv`, ` ```dot ` blocks of Markdown, AsciiDoc and reStructuredText: drawn by `dot` (5 seconds, 64 KB at most; it opens no file they name), else their source | L2 | `graphviz` |
| Diffs and patches | L3 | `diff_view` |
| Logs | L3 | `log_view` |
| Jupyter notebooks | L3 | `notebook` |
| Spreadsheets `.xlsx` / `.ods`: all the sheets on one page (10,000 rows in all) or one, chosen in the bar above; sorted and filtered as a CSV, by the values of the file; the charts of `.xlsx` below | L3 | `spreadsheet`, `sheet_charts`, `chart_svg`, `table_order`, `preview_table` |
| SQLite (libsqlite3, optional): all the tables and views on one page or one, sorted and filtered as a spreadsheet (rows read for at most 5 seconds) | L3 | `sqlite_view`, `table_order`, `preview_table` |
| Apache Parquet: first rows, schema, row groups, metadata (ZSTD pages with libzstd, optional) | L3 | `parquet_view`, `parquet_meta`, `parquet_pages` |
| NumPy arrays `.npy`, `.npz`: type, shape, first values | L3 | `numpy_view`, `byte_source` |
| Model weights `.safetensors`, `.gguf`: parameters, metadata, tensors | L2 | `model_info`, `byte_source` |
| Fonts | L3 | `font_info` |
| Word `.docx`: pages (size, margins, header / footer on each page); `m`: text with fonts, colours, paragraph layout, lists, tables, header / footer | L3 | `docx`, `docx_styles`, `doc_writer`, `doc_pages` |
| OpenDocument `.odt`: pages from the styles (fonts, colours, spacing, lists, tables, pictures, master page); `m`: text (HTML) | L3 | `odt_reader`, `odp_styles`, `doc_pages`, `odf` |
| RTF: its pages, with styles, lists, tables, pictures, the header and the footer; `m` shows the text (footnotes and text boxes are left out) | L3 | `rtf_reader`, `doc_pages` |
| Word 97-2003 `.doc`: same as `.docx` but pictures; page of the first section (SEPX) (Word 6 / 95: text, L2) | L3 | `doc_reader`, `doc_writer`, `doc_pages` |
| Excel 97-2003 / 5.0 `.xls` | L3 | `xls_reader`, `spreadsheet`, `table_order`, `preview_table` |
| PowerPoint `.pptx`: slides drawn with their layout, master and theme | L3 | `pptx`, `pptx_shapes`, `pptx_build`, `slide_render` |
| PowerPoint 97-2003 `.ppt` / `.pps`: slides drawn from their drawings | L3 | `ppt_reader`, `slide_render` |
| OpenDocument presentations `.odp`: slides drawn with their master page and styles | L3 | `odp_reader`, `odp_styles`, `odp_geometry`, `odp_text`, `slide_render` |
| Other OLE2 compound files (properties, streams) | L1 | `ole_reader`, `ole_props`, `office97` |
| Mail messages `.eml` / `.emlx`, Outlook `.msg`, TNEF `winmail.dat` | L3 | `mail_message`, `mail_view`, `mail_msg`, `mail_tnef` |
| Mailboxes (mbox), Maildir and MH folders | L2 | `mail_box`, `mail_dir` |
| Outlook stores `.pst` / `.ost`, Outlook Express `.dbx` | L1 | `mail_store` |
| EPUB | L2–L3 | `epub` |
| Comic books `.cbz`, `.cbt`; `.cbr`, `.cb7` with libarchive: a page at a time | L3 | `comic`, `picture_pixels` |
| Man pages (gzipped too) | L2 | `man_view` |
| Archives (ZIP, tar, gzip, ar; 7z, RAR, xz, ISO... with libarchive) | L2 | `archive_listing` (also opened as folders in the explorer: `archive_tree`) |
| Certificates, keys, requests | L2 | `cert_view` |
| Calendars, contacts, `.desktop` | L2 | `card_view` |
| gettext catalogs `.po` / `.mo` | L2 | `gettext_view` |
| Java class files `.class`: class, target version, hierarchy, fields, methods | L2 | `class_info` |
| WebAssembly `.wasm`: version, functions, memory limits, imports, exports | L2 | `wasm_info` |
| BitTorrent `.torrent`: name, total size, piece size, files table, trackers | L2 | `torrent_info` |
| Python bytecode `.pyc` / `.pyo`: version, PEP 552 flags, functions, symbols | L2 | `pyc_info` |
| TeX font metrics `.tfm`, `.vf`, `.pfb`: family, scheme, design size, parameters | L2 | `tfm_info` |
| Packet captures `.pcap` / `.pcapng`: link type, snaplen, packet timeline, protocols | L2 | `pcap_info` |
| ELF executables / libraries / objects | L1 | `elf_info` |
| Windows programs / libraries (PE): architecture, version details, signature named, imports, exports | L1 | `pe_info`, `byte_source` |
| macOS programs / libraries / objects (Mach-O, universal): architectures, system, libraries, symbols | L1 | `macho_info`, `byte_source` |
| Canvas notes: the page drawn by the Canvas tab's own widgets | L3 | `canvas_preview` |
| Directories | L2 | `dir_preview`, `dir_summary` |
| Any other binary | L0 | `hex_dump` |

`make preview-coverage DIR=/usr/share`: 2.3 % of 91,731 files end at the hex
dump (13.7 % before the preview work). Most of the rest are TeX font metrics
(`.tfm`, `.vf`, `.pfb`, `.pfm`) and files without an extension.

### Targets

- **Coverage**: under 2 % of the files of a real home directory at L0.
- **Fidelity**: L3 for every common format except archives (L2).
- **Speed**: p95 time to first paint per format within the budgets of
  rule 1.

## Format notes

- **Old Office files** (`.doc`, `.xls`, `.ppt`): OLE2 compound files read by
  `ole_reader` (FAT, DIFAT, mini stream; loops and out-of-range sectors
  rejected). One `FileKind::Ole`; the format comes from the stream names
  (`WordDocument`, `Workbook` / `Book`, `PowerPoint Document`), the
  extension only breaks ties. The property sets (`ole_props`) give the
  summary card. Encrypted files show the card and "Encrypted"; a parse
  failure or another compound file (`.msi`, `.vsd`...) shows the card and
  the stream list. `.doc` formatting comes from the style sheet (STSH, base
  styles and their UPXs), the font table and the CHPX / PAPX FKPs; the
  header and footer from the header stories (PlcfHdd). Lists are shown as
  bullets (numbering formats are not read). LibreOffice cannot write Word 95 / Excel 5, so those paths are
  tested with files built in the tests (`rust/lookin/tests/unit/support/ole_builder.rs`).
- **Slides** (`.pptx`, `.ppt`, `.odp`): drawn with cairo and Pango into one
  picture per slide in the worker thread (`slide_render`); the speaker notes
  stay text below each picture, so they can be searched. `+` / `-` / `0`
  zoom the pictures (up to 3x: the slides are drawn again at that size,
  `PreviewInput.zoom`). Charts are
  drawn from the values saved beside them (`chart_svg`: bars, lines, areas,
  pies, rings, points; 3D ones flat; no data labels nor trend lines), the
  other kinds (radar, surface...) and
  diagrams show as labelled boxes, metafile pictures (EMF, WMF) are drawn
  as SVG (`metafile`), and `.ppt` text keeps the text type the file gives it (LibreOffice
  exports titles as plain text boxes). LibreOffice also writes its default
  drawing style (blue fill and outline) on exported `.ppt` text boxes
  without showing it: those two values are skipped on text boxes.
  `.odp` custom shapes evaluate their `draw:enhanced-path` with its
  formulas; gradients have two colours (axial and radial ones are
  approximated), dashes have one pattern, line ends (arrows), 3D, fontwork
  and animations are not drawn, and embedded objects (charts) show only a
  PNG or SVG replacement picture (not the `.svm` metafiles).
- **Mail**: `mail_message` parses RFC 5322 / MIME (encoded words, any
  charset, base64 / quoted-printable, RFC 2231 names; large parts listed,
  not decoded). Remote content is never fetched. mbox files can be
  gigabytes: only their beginning and end are read; `PgDn` / `PgUp` step
  from the list into each message. Maildir / MH folders get the mailbox
  table instead of the directory listing. `.msg` goes through `ole_reader`
  (compressed RTF bodies through `rtf`); encrypted ones are recognized by
  their `IPM.Note.SMIME` class. TNEF dates are taken as UTC when the MAPI
  submit time is missing.
- **Outlook stores** (`.pst`, `.ost`, `.dbx`): libpff is not available, so
  they stay at L1 (format, ANSI or Unicode, size with a truncation check,
  encryption, message count of a `.dbx` folder); the card suggests
  exporting with `readpst` / `undbx`.

### Out of scope

Exact Office page layout, CAD files, 3D models, encrypted
files (they fall to L1 or L0); Word for DOS / Word 2, Excel 2–4 (not
compound files); pictures in workbooks, charts of `.xls`, `.ppt`, `.doc` and
OpenDocument files; sending or
fetching mail, decrypting S/MIME or PGP (shown as "Encrypted message" with
the sender and subject), mail client databases (previewed as SQLite).

## Known issues

- **GTK warning "Trying to snapshot GtkGizmo ... without a current
  allocation"**: after a wide table preview followed by narrower ones, GTK
  sometimes draws the trough of the preview's own scrollbar before
  allocating it. Nothing is drawn wrong. It does not happen with plain text
  previews; clearing the buffer first, overlay scrollbars off, a forced
  resize and an `ALWAYS` scrollbar policy did not help. `make ui-shots`
  tolerates exactly this message for now; the cause is still to be found.

## Adding a format: definition of done

- [ ] Detected by content (magic number) and by extension; unit test in
      `rust/lookin/tests/unit/core/file_types.rs`.
- [ ] Parser in a layer 1 module with a unit test suite
      (`rust/lookin/tests/unit/<dir>/<module>.rs`, docs/testing.md),
      including truncated and corrupted fixtures, and an entry in
      `RULES` of `tools/check_deps.py`.
- [ ] One case in `FileKind::doc_builder()` (`preview_formats`).
- [ ] Bounded read, worker thread, cancellation honoured.
- [ ] Falls back one level down on parse failure.
- [ ] `m` toggles rendered / raw.
- [ ] Headings tagged for the tagbar (see "How it is built"), if the format
      has any.
- [ ] Within the latency budget in `make bench-preview`.
- [ ] Fixture + `shot` in `tests/ui/formats.sh`; screenshot checked.
- [ ] File-type icon: VS Code already maps most extensions
      (`file_type_icons`); a missing one goes into `LANGUAGES` in
      `tools/gen_file_icons.py`, then regenerate.
- [ ] Coverage table and preview list above, `CHANGELOG.md` updated;
      `make check` passes.
- [ ] One commit per format.
