# Changelog

All notable changes to Dogubako are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/). Alpha releases may change anything.

## [Unreleased]

### Added

- **Make a tool** (desktop app and servers, with a Plain words model): describe
  a tool ("look up a book by its ISBN") and the model writes its manifest from
  the same skill agents use. Dogubako installs it as a draft only you can see,
  runs its recorded tests, sends failures back to the model (three tries at
  most) and shows what the tool can reach (the one web host, or the program
  and whether it may use the internet, the files and folders it gets) before
  you add it or throw it away. "Rename my scans by date and shop" becomes a
  preset of Batch Rename that previews the new names first. A request no
  manifest can do gets a plain explanation and the nearest tools. Open it
  from the command palette (Make a tool), or from a search nothing matches.
  Install reports (`--json extensions install`) now include `access`.
- **Preset manifests** (`[preset]`): an extension that runs one built-in tool
  with some values fixed, such as Batch Rename with
  `template = "{doc_date}_{first_line}{ext}"`. It must declare the built-in
  tool's permissions, can't fix file or folder values, and its page shows the
  built-in tool's preview and results.
- **Batch Rename reads each file's text**: `{doc_date}` (the first date in a
  PDF or text file, as YYYY-MM-DD) and `{first_line}` (its first line, made
  safe for a file name). Photos and scans with no text in them (pictures, or
  PDFs with no text layer) are read with OCR when Tesseract is installed; a
  file OCR can't read, or a missing OCR engine, is named in the preview. A new
  **New names** list renames exactly the files you list (`current => new`),
  and every run returns the list that undoes it.

### Changed

- **Tools written by an agent or by Make a tool are held to what they
  declare.** A dev-slot tool that runs a program now runs it only inside the
  sandbox (bubblewrap on Linux), even when the instance's sandbox is off, and
  it stays that way after it is promoted (`contained` in `trusted.toml`).
  Where there is no sandbox (macOS, Windows) such a program run is refused.
  An agent's recorded tests still run there as before, but a Make a tool
  draft's tests never run its program outside the sandbox until you add it
  (`sandboxed` on dev installs, kept in `dev/authors.toml`). Installing a reviewed manifest as
  trusted (`dogubako extensions install`) gives full rights as before. Such
  `[http]` tools no longer follow redirects to another host.
- **The add-a-tool skill** (`dogubako skill`) now lists the error codes a test
  can expect, how to record an HTTP error, when not to mark a setting
  `required`, JSON path tips, where dependency ids come from, and what one
  manifest can't do (chaining tools, folder loops, renaming files), found by
  having fresh agents build five tools from the skill alone.

- **The browser edition is now a whole site that opens on the tools.** Open or
  drop a file, or pick a tool, with nothing to read first. A plain top bar
  leads to the documentation, MCP setup, pricing, downloads, an About page
  drawn from the original homepage, and an account page. Desktop and server
  installs keep their own home screen and look.

- **Word documents are read by Dogubako's own converter.** Converting DOCX to
  Markdown, HTML or any other format, or typesetting it to PDF, no longer
  needs Pandoc: styles, headings, nested and numbered lists (also as
  LibreOffice writes them, one numbering per item), tables, footnotes and
  endnotes, links (including Word's HYPERLINK fields and links to headings),
  images and Office Math formulas (as TeX) come through. On Pandoc's own DOCX
  test files the text matches Pandoc's reader, and a 97,000-word document
  reads in 0.12 s instead of 3 s.

- **OpenDocument text (ODT) is read by Dogubako's own converter** too:
  headings, LibreOffice's direct formatting, lists (including lists that
  continue an earlier one), tables, notes, links, images and formulas (read
  back from MathML as TeX). On Pandoc's own ODT test files it reads several
  documents Pandoc's reader returns empty (Roman-numbered and mixed lists,
  horizontal rules, Unicode text).

- **EPUB books are read by Dogubako's own converter**: chapters in reading
  order, pictures embedded, links between chapters kept, the title page
  turned back into title and authors. HTML input (and EPUB chapters) now
  also brings back footnotes, task-list checkboxes and formulas written as
  MathML or as Pandoc's HTML math.

- **Convert Markup Documents runs on Dogubako's own converter** for Markdown,
  HTML, CSV and notebook input into 14 text formats (HTML, Markdown, GFM,
  CommonMark, plain text, reStructuredText, LaTeX, Org, AsciiDoc, MediaWiki,
  Textile, DocBook, RTF and Typst), so these conversions no longer need
  Pandoc, and the browser no longer downloads the 56 MB Pandoc module for
  them. Converting this repository's documentation to each format and back
  through Pandoc keeps 99.8% or more of the words. Pandoc is still used for
  the other input formats; `DOGUBAKO_MARKUP_ENGINE=pandoc` restores Pandoc
  for everything for one release.

- **Markdown to PDF no longer needs Pandoc or LibreOffice.** Documents are
  typeset in-process with Typst and its bundled fonts (Libertinus Serif, New
  Computer Modern for formulas, DejaVu Sans Mono for code), in about 0.1 s per
  document instead of a LibreOffice start-up. HTML blocks inside Markdown
  (centered headings, logos) are typeset instead of dropped, long code in
  table cells wraps inside its column, and scripts the bundled fonts lack
  (CJK, Arabic, ...) use the system's fonts. Images inlined as data URLs are
  embedded; the document still cannot read any other file. Pandoc with
  LibreOffice is used only for input formats Dogubako does not read yet, or
  with `DOGUBAKO_MARKUP_ENGINE=pandoc`. The browser edition gets this tool
  later, as a separate download.

- **Word (DOCX), OpenDocument (ODT) and EPUB output no longer need Pandoc.**
  Dogubako writes these packages itself, with headings, lists, tables,
  footnotes, links and embedded images. Formulas become real equations:
  Office Math in Word, MathML in ODT (editable in LibreOffice Math) and EPUB.
  EPUB files get one chapter per top-level heading and a table of contents,
  and pass EPUBCheck 5.2 for every page of this repository's documentation.

- **OCR PDF no longer needs Poppler.** Pages are rendered for Tesseract on
  Dogubako's own renderer; on a 3-page test the recognized text matches the
  Poppler-rendered run word for word (99.5%). Only Tesseract is required now.
  `DOGUBAKO_PDF_RENDERER=poppler` switches back for one release.

- **The browser edition no longer contains qpdf either.** Compress PDF
  (lossless) now runs in the browser on the same code as the desktop, and
  OCR to a searchable PDF joins its pages on our own code. With Poppler
  already gone, the browser edition has no external PDF engine left.

- **The browser edition no longer contains Poppler.** Every PDF tool there
  runs on Dogubako's own code, so the Poppler WebAssembly module (and its
  bundled fonts) is gone from the download, and the browser build no longer
  carries any GPL PDF engine. The `DOGUBAKO_PDF_RENDERER=poppler` fallback
  stays on the desktop, server and CLI for this release.

- **Merge, Split, Extract Pages, Reorder, Rotate and Delete Pages run on
  Dogubako's own code** instead of qpdf, on the desktop, the server, the CLI
  and in the browser (which no longer loads qpdf for them). Every page of a
  990-page test set comes out the same as before. They are faster (reversing
  the 756-page PDF specification: 1.4 s instead of 1.9 s) and the files are
  smaller (7.3 MB instead of 21 MB for that reversal), because only what the
  chosen pages use is copied and objects are packed into compressed streams.
  Outlines, page labels, forms, tags and document info are kept as before;
  merged copies of the same form keep separate fields. Files that open
  without a password but restrict printing or editing keep those restrictions,
  as before. For one release `DOGUBAKO_PDF_ENGINE=qpdf` switches all six tools
  back to qpdf.

- **Protect PDF and Remove PDF Password run on Dogubako's own code** instead of
  qpdf, in the browser too. Protection is AES-256 (PDF 2.0) with the same
  permission choices; unlocking opens AES and older RC4 files with either
  password and still refuses a wrong one. `DOGUBAKO_PDF_ENGINE=qpdf` switches
  them back for one release.

- **Compress PDF's lossless step runs on Dogubako's own code** instead of
  qpdf, and no longer needs Ghostscript for the lossless preset. It drops page
  resources the page never uses, recompresses streams at the highest level,
  merges identical streams and packs objects into compressed streams. Files
  come out smaller than with qpdf (the 756-page PDF specification: 7.5 MB
  instead of 8.7 MB, in 2.0 s instead of 3.3 s). `DOGUBAKO_PDF_ENGINE=qpdf`
  switches it back for one release. Image downsampling still uses Ghostscript.

- **Text extraction runs on Dogubako's own code** instead of Poppler's
  `pdftotext`: Extract Text, Compare PDF Text and Extract Text from Document,
  in the browser too, which no longer downloads Poppler for them. Columns,
  headers and section rules are read in order, words broken over two lines
  are joined, TeX accents are put back on their letters, and text that is
  clipped away (invisible on the page) is left out. "Preserve layout" keeps
  columns side by side like before. On the test corpus it finds 98–99.7% of
  the words pdftotext found, in less time. `DOGUBAKO_PDF_RENDERER=poppler`
  switches back for one release.

- **Extract Images runs on Dogubako's own code** instead of Poppler's
  `pdfimages`, in the browser too. JPEG and JPEG 2000 images are saved exactly
  as stored; other images come out pixel for pixel the same as before, but
  with their transparency kept in the PNG instead of a separate mask file. It
  is about 10x faster (83 figures of the GPT-3 paper: 1.2 s instead of
  11.8 s). `DOGUBAKO_PDF_RENDERER=poppler` switches it back for one release.

- **PDF Info runs on Dogubako's own code** instead of Poppler's `pdfinfo`
  and `pdffonts`, in the browser too, which no longer downloads Poppler for
  it. It reports the same fields and the same font list (checked on the test
  corpus), and is faster (the 756-page PDF specification: 0.7 s instead of
  1.2 s).

- **No tool needs qpdf any more.** OCR assembles its searchable PDF on
  Dogubako's own code, and PDF Info reads the encryption and permissions
  itself (word for word what qpdf reported), in the browser too, which no
  longer downloads qpdf for it. Text extraction, image extraction and Compare
  Text count pages with Poppler, which they already use. qpdf stays bundled
  for one more release only for the `DOGUBAKO_PDF_ENGINE=qpdf` switch.

- **Smaller encrypted PDFs.** Files written with a password or with
  restrictions (protect, and page tools on restricted files) now pack their
  objects into compressed streams too.

- **Flatten Forms & Annotations and Fill PDF Form run on Dogubako's own code**
  instead of qpdf, in the browser too. Field appearances are generated and
  annotations drawn into the page the same way as before (a filled IRS 1040
  comes out pixel for pixel the same). Fields whose form names no font are
  now drawn in Helvetica instead of being left blank. `DOGUBAKO_PDF_ENGINE=qpdf`
  switches Flatten back for one release.

- **Optimize for Web (linearize) runs on Dogubako's own code** instead of
  qpdf, in the browser too. Files open page-first in viewers as before, pass
  qpdf's linearization check, and are smaller: objects are packed into
  compressed streams (the 756-page PDF specification: 8.3 MB instead of
  21.5 MB, in 1.1 s instead of 2.9 s). Files that open without a password keep
  their encryption. `DOGUBAKO_PDF_ENGINE=qpdf` switches it back for one
  release.

- **Repair PDF runs on Dogubako's own code** instead of qpdf, in the browser
  too. It rebuilds broken cross-reference tables and wrong offsets like qpdf
  did, and also recovers files cut off before their end that qpdf gave up on,
  rebuilding the page list when the catalog is lost. What was fixed is listed
  as warnings in the report. `DOGUBAKO_PDF_ENGINE=qpdf` switches it back for
  one release.

- **PDF to Images renders pages with Dogubako's own code** instead of
  Poppler, on the desktop, the server, the CLI and in the browser. It needs no
  engine, renders pages in parallel and is much faster: the 756-page PDF
  specification at 60 DPI took 2.2 s instead of 61 s. Transparent backgrounds
  and TIFF output now work in the browser too. The renderer is
  [hayro](https://github.com/LaurenzV/hayro), a pure-Rust PDF rasterizer. For
  one release, `DOGUBAKO_PDF_RENDERER=poppler` switches back to Poppler.

- **25 overlapping tools merged into the tools that already covered them
  (250 → 225)**, with nothing lost. Old names keep working everywhere (app
  links, favorites and recents, MCP, the HTTP API, the CLI, permission rules
  and the browser edition): a retired id forwards to the tool that replaced it,
  with its options translated. `dogubako tools aliases` prints the mapping.
  - Hash & Verify (`files.hash`) now hashes pasted text too, has every
    algorithm the old Hash Generator had (SHA-2/SHA-3, Keccak, BLAKE2/3, CRC32,
    xxHash) plus base64 output, and verifies checksum lists. It replaces
    `dev.hash` and `files.checksum_verify`.
  - Find & Replace (`text.replace`) gained a regex switch, case, whole-word,
    flags and a replacement limit; replaces `text.regex_replace`.
  - Extract Archive (`files.archive_extract`) lists contents (`list_only`) and
    unpacks single .gz/.zst/.xz/.bz2/.br files; Create Archive
    (`files.archive_create`) also compresses single files. They replace
    `files.archive_list`, `files.decompress` and `files.compress`.
  - System Info (`system.overview`) has a section picker for CPU, memory,
    disks, hardware, OS, network interfaces, uptime, temperatures and battery,
    replacing the nine single-view system tools.
  - Also merged: QR & Barcode Reader (`dev.qr_read`), QR Code Generator with
    styles and a logo (`design.qr_style`), Markdown Preview & HTML,
    Count text with word frequency, Inspect Characters (`dev.string_inspect`),
    DNS Lookup with reverse lookups, Resize Images for thumbnails, Image Info
    with a fast mode for bulk dimensions, Image Colors & Palette, and Extract
    Audio (`audio.extract_from_video` → `video.extract_audio`).

- **Batch image tools use every core**: resize, convert, compress, thumbnails,
  crop, rotate, adjust, watermark, denoise, extend, face blur and the SVG
  tools now work on several files at once (one per core, at most 12) instead
  of one after another. Twelve 12 MP photos resize about 3.7× faster on a
  4-core machine; a 10–12 core Mac should see close to 10×. Outputs, tables
  and errors keep the input order. Files that would share an output name
  still run one after another, so the first input keeps the plain name, and
  very large images share a memory budget (half the machine's memory).
- **Faster CSV tools on big files**: a CSV is parsed once instead of twice
  when the header row is detected, Filter & Sort works out each cell's sort
  key once instead of on every comparison, and Column Statistics finds text
  minimums and maximums without sorting. On a 500,000-row file: sorting
  3.8 s → 1.7 s, statistics 5.7 s → 2.6 s. Results are unchanged.
- **Faster tool listing**: `dogubako tools list`, `dogubako deps` and the
  catalog probe the installed engines side by side instead of one after
  another (0.43 s → 0.19 s here). They run the same probes as before.

### Fixed

- **Video Preview Clip** samples separate stretches of picture without
  replaying the end of one clip at the start of the next. A longer audio
  track could previously leave a preview with no picture.
- **Trim Video and Convert Video** preserve frame timing on variable-rate
  recordings with sparse frames. Trim reports an empty selection when the
  requested interval contains only audio or falls between frames. Encoders
  that need even dimensions pad odd edges and explain the adjustment.
- **Extract Frames and Video Thumbnail** report the time of the frame
  actually decoded for a timestamp. Repeated requests get separate files.
  Missing frames are reported, including when an image encoder leaves an
  empty file. JPEG and WebP thumbnails now use the same end-of-video
  fallback as PNG.

- **Plain words says where requests really go.** With Ollama or LM Studio
  picked, Settings promised that nothing leaves your machine even when the
  address pointed at another computer, or at the server on a self-hosted
  install. It now names the host the requests go to, before anything is sent,
  and the model menu, the **Do it** rows and the request page show it too.

- **Deeply nested Markdown or HTML can no longer crash Dogubako.** Thousands
  of nested quotes, lists or elements used to overflow a worker's stack and
  abort the whole process; the readers now flatten anything nested more than
  64 levels deep, and Word files nested beyond any real document are refused.

- A page placed twice (Reorder with a repeated page, Merge with repeated
  ranges) gets its own copy of its form fields, named apart from the
  originals (`name+2`), instead of fields that belonged to no form. Field
  names stored as UTF-16 get the suffix in UTF-16 too.

- **Video Thumbnail at the end of a video** gives the last frame. In "At a
  specific time", 100% or a time past the end used to return a frame from the
  opening without saying so, and a time just after the last frame failed with
  a missing-file error. 100% is now the last frame that decodes, with its own
  time, and any other time past it says that the last frame was used. A
  percentage also works for files that carry no duration.

## [0.1.0-alpha.3] - unreleased

### Added

- **Manifest tests check folders and request URLs**: `[[tests]]` can create a
  sample folder for a text or folder parameter with `dirs = { root = { "a.txt"
  = "..." } }` (inside the test's temp dir; other host paths stay refused), and
  tests with a recorded HTTP response can assert the request with
  `expect.url` or `url_contains`. The store's Weather tool now checks its saved
  and overridden location, units and days.
- **Linux desktop app**: each release now has `Dogubako_<version>_amd64.deb`
  for Debian 12+ and Ubuntu 22.04+. It is built in an Ubuntu 22.04 container
  and started on Debian 12 and 13 and Ubuntu 22.04 and 24.04 before upload.
  No AppImage yet, because it would bundle LGPL WebKitGTK that the source
  offer doesn't cover. No RPM, because rpm rejects the pre-release version.
  Pre-release packages carry Debian versions like `0.1.0~alpha.3`, so apt
  upgrades them to the stable `0.1.0`.
- **Official tool store**: reviewed tools that aren't built in, installed from
  `https://docs.dogubako.app/store/index.json` after checking each manifest's
  SHA-256. Settings → Tool store (search, Install, Update), `dogubako store
  search|install|update|list`, `GET /api/v1/store` and `POST /api/v1/store/install`.
  The first store tools: Weather (current conditions and a 1–7 day forecast,
  saved location and units with per-run overrides), Exchange Rates, Define a
  word, Print and Print Status (CUPS). Store entries can name the oldest
  Dogubako that runs them (`min_dogubako`), and older apps don't offer them.
  `DOGUBAKO_STORE_URL` / `store_url` points at another index or turns the store
  off. (#88, #89, #91, #93)
- **Tool packs and custom install**: built-in tools are grouped into one pack
  per category, and an install can turn packs off. The desktop app asks once
  on first launch (Everything stays the default). Settings → Tools and the
  web admin change it without a restart; `DOGUBAKO_PACKS` and the server's
  `packs` setting apply at startup. Turning a pack off can remove engines and models only it
  used. A tool of a turned-off pack fails with `not_installed`. (#83, #86)
- **Search shows tools you don't have**: the command palette lists matching
  tools from turned-off packs and the store under Not installed, with Install
  (or Ask your admin). MCP `dogubako_search_tools` takes `include_available`. (#90)
- **One-click engine and model downloads** on a tool's page and in its
  missing-engine or missing-model error, instead of a link to Settings. (#81)
- **Tools reload without a restart**: installed, removed or edited tools show
  up in the server, desktop app and MCP clients right away
  (`POST /api/v1/admin/reload`, `GET /api/v1/tools/events`). Runs keep the tool
  they started with. (#84)
- **Extensions in one step**: `dogubako extensions install <file or URL>`,
  `POST /api/v1/extensions/install` and the desktop app validate a manifest,
  install it, pin its SHA-256, reload and run its tests, and report the result.
  A manifest that collides with a built-in tool, or with an installed
  extension unless it is installed with replace, changes nothing. (#87)
- Extension manifests can declare required programs (`requires = ["cups"]`),
  per-installation settings (`[[settings]]`, kept outside the trusted
  manifest, so editing them keeps the trust pin), one HTTP GET request
  (`[http]`, held to the network policy) instead of a command, text output,
  label sets and columnar tables, `destructive` and a Run button label, and
  recorded `[[tests]]` that need no network or program. (#80, #82, #85, #89, #91)
- **Agent skill for adding tools**: `dogubako skill` prints a short `SKILL.md`
  that takes an agent from "I want my agents to do X" to a working tool: it
  checks installed tools, packs and the store first, then writes a manifest
  from the weather (HTTP) or print (command with settings) example, installs it
  in its dev slot, tests it and asks a human to promote it. The extensions docs
  now cover packs, settings, `requires`, HTTP, the dev slot, the store and
  one-step install.
- **Dev slot for agent-built tools**: manifests in `extensions/dev/` (or
  `dogubako extensions install --dev`) load without a trust pin and reload when
  edited, are marked Dev, and are visible only to the user or token that
  installed them. `dogubako extensions promote <id>`, the Promote button or
  `POST /api/v1/extensions/<id>/promote` (an owner or admin, never an API token)
  moves one to the trusted folder and pins its hash.
- **MCP authoring tools** for agents with the new policy-only
  `extensions_author` permission: `dogubako_extension_install`,
  `dogubako_extension_test`, `dogubako_extension_status` and
  `dogubako_store_install`. Extensions an agent writes install into the dev
  slot, and promoting them to trusted stays with a human; reviewed store tools
  install as trusted. (#94)

### Changed

- **The desktop app follows pack changes the CLI saves** (`dogubako packs
  disable ... --remove-unused` updates the open app and Settings → Tools), and
  the first-launch setup estimate counts an engine or model shared by several
  packs once. (#108)
- **Print Status** (store) can list a queue's last jobs, so a print that timed
  out without a job ID can be found before retrying, and jobs sent to a printer
  class report as printing. Store manifests can add `when` to output cases
  (`min_dogubako = "0.1.0-alpha.3"`). (#100)
- **Extension settings**: a manifest's `[command]` can pass settings as
  environment variables (`env = { NAME = "{settings.api_key}" }`), so secrets
  stay out of the command line. Settings can be `path` or multi-choice `enum`,
  and tools in the dev slot have settings too, which each author configures for
  their own tools. (#102)
- **Store installs match what was reviewed**: installing from the store
  (Settings, palette, `POST /api/v1/store/install`, MCP, `dogubako store install
  --expect-version/--sha256`) refuses when the entry's version or SHA-256 has
  changed since it was shown. A tool your policy hides tells you so after
  install instead of opening. (#98)
- **MCP store search** fetches the store index on a fresh install, refreshes it
  hourly, and counts store matches in `total`. (#101)
- **Pack inventories list optional engines and models** (ImageMagick for HEIC
  decoding, Silero VAD, Whisper for caption-less URLs), and `dogubako packs
  disable --remove-unused` also cleans engines the desktop app downloaded. (#103)
- **Live tools** (QR, Regex, colours, Diff, system dashboards) have a **Run now**
  button and Ctrl/Cmd+Enter that save a run to History; live updates still
  don't. (#97)
- dogubako.app, the README and the docs say how many tools there are from the
  tool list itself (250, not 249), and `release.py` fails a release or pull
  request whose websites disagree with it on tool counts or downloads. The
  download page links the Linux, macOS and Windows command-line builds. (#78, #79)
- Ship release fails its docs deploy instead of skipping it when the
  Cloudflare secrets are missing, and RELEASING.md covers redeploying a release
  whose site deploy failed. (#76, #77)

## [0.1.0-alpha.2] - 2026-11-20

The second alpha. Full notes: [docs/releases/v0.1.0-alpha.2.md](docs/releases/v0.1.0-alpha.2.md).

### Added

- yt-dlp's redirects and media downloads in Transcribe Video URL now follow the network policy (private addresses are refused on servers that allow only public ones).
- **Transcribe Video URL** (`speech.transcribe_url`): paste a YouTube, TED,
  Vimeo or other video-site link and get the full transcript. It uses the
  site's published or auto-generated captions (pick the language), or
  downloads the audio and transcribes it offline with Whisper when there are
  none. The result names the source, language and whether it is captions or
  generated text, keeps timestamps, and exports as text, SRT, WebVTT, JSON or
  Markdown. Needs [yt-dlp](https://github.com/yt-dlp/yt-dlp); see
  [Video URL transcripts](https://docs.dogubako.app/app/video-url-transcripts/).
- Podman support: the compose file labels `./data` for SELinux (`:z`) and
  declares the health check itself, and `deploy/dogubako.container` is a
  Quadlet unit with the same hardening, so the container starts at boot. New
  Podman page in the self-hosting docs.
- Optional background removal in the Docker image: build with
  `DOGUBAKO_WITH_REMBG=1` to include rembg and its pinned dependencies.
  rembg's six models are in the model registry (SHA-256 pinned); once a model
  is downloaded, Remove Background runs without the network.

### Changed

- In the Docker image, **Settings → Dependencies** and `dogubako deps` name the
  `.env` build option that adds a missing engine (for example
  `DOGUBAKO_WITH_OFFICE=1`) instead of offering apt, brew or winget commands.
  `/api/v1/deps` reports `docker_image`.
- The engine lock records the exact upstream source of every bottle, and the
  release's engine-sources tar is built only from those pins, with each
  download checked against its SHA-256 or git commit.
- The engine-sources tar includes each bottle's exact Homebrew recipe and the
  patches and resources it applies, and jbig2dec's source pin is the tag
  archive its bottle was built from. (#26)
- Website: a command palette, a pause for the hero demo, a docs link back to
  the home page, and versioned CSS and script links so a deploy never pairs
  new pages with cached styles.

### Fixed

- The Docker image builds on arm64: its Debian packages are pinned per
  architecture. (Releases still publish linux/amd64 only.)
- The install guide no longer lets `tailscale serve` replace a service that
  already uses HTTPS port 443 on the host.
- Website tools search no longer shows rows it hid.
- `speech.transcribe` and `speech.subtitles` with translate on no longer start
  the output with an unpaired `"` that Whisper adds, and cue and word times on
  short clips stay within the media duration instead of ending at 0:30.
- `speech.transcript_convert` keeps WebVTT cue settings (`align:`, `line:`,
  `position:` ...) on WebVTT output and drops inline `<b>`/`<i>`/`<u>` markup
  from text, JSON and Markdown output.
- Downloading the `whisper-small.en-tdrz` model (speaker turns) no longer
  fails with 404: it now comes from `akashmjn/tinydiarize-whisper.cpp` on
  Hugging Face, and its pinned size is corrected.
- Detect Faces and Blur Faces reject a threshold below 0.1 with an
  `invalid_input` error instead of panicking at 0.
- The Linux x86-64 CLI (`dogubako-x86_64-unknown-linux-gnu`) is built against
  glibc 2.28, so it starts on current stable distros again. 0.1.0-alpha.1
  needed glibc 2.43 and failed on Debian 13. Minimum: glibc 2.28, which means
  Debian 10+, Ubuntu 20.04+, RHEL / AlmaLinux / Rocky 8+ and Fedora 29+.
  Musl distros such as Alpine are not supported; use the Docker image there.
- Convert Audio to Ogg Vorbis no longer fails on default settings: with a
  fixed bitrate, the bitrate (and if needed the sample rate) is fitted to what
  libvorbis accepts for the input, with a warning when it changes.
- Convert Markup to ODT works when Pandoc runs with `--sandbox`.
- Tool forms show validation errors before Run, disable Run until they are
  fixed, mark a result as stale once its inputs change, and always offer Reset.
- PDF to Images with a transparent PNG background works: it renders with
  `pdftocairo`, since `pdftoppm` has no `-transp` flag.
- Add Subtitles rejects WebM output for sources WebM can't hold as-is (such
  as h264/aac) before running FFmpeg, instead of failing with `Error: external`.
  The app shows the warning under Format as soon as WebM is picked, before Run:
  tools can now check their inputs ahead of a run (`POST /tools/{id}/check`,
  the desktop `check_tool` command).
- Convert Audio rejects a sample rate the target encoder can't use (MP3 tops
  out at 48 kHz) as invalid input on `sample_rate`.
- Create Archive and Compress check the compression level against the format
  (zip level 0, gzip above 9) and reject an out-of-range level instead of
  failing at run time or clamping it silently.
- Extract Subtitles rejects a `track` past the last subtitle track instead of
  succeeding with no output.
- Regex Tester's Pattern field accepts multi-line verbose patterns, and an
  empty pattern or test text hides the previous matches.
- Convert Document rejects a target the input's LibreOffice app can't write
  (for example XLSX from a text document) and lists the formats it can; when
  LibreOffice still fails, the error shows only its `Error` lines.
- Compare Text's whitespace option now applies at word and character
  granularity, not only per line.
- Failed engine runs show the engine's reason (the first failure line of its
  output) instead of "Error: external" in the GUI.
- Compress Audio keeps M4A levels distinct on low-rate audio by scaling them
  under the AAC encoder's ceiling (with a warning), fixes the Voice label and
  caps MP3 at 320 kbit/s.
- Convert Audio's Bitrate field stops at 320 kbit/s for MP3 (it accepted up
  to 640 and failed at Run); numeric params can lower their maximum while
  another param has a given value (`max_if`).
- Number fields keep typed decimals and a minus sign on WebKitGTK (Linux
  desktop), and reject non-decimal text such as `0x3`.
- Live system dashboards mark the last reading out of date when a setting is
  invalid, instead of staying on Loading.
- Same-named tools have distinct titles (Reduce Image Noise / Reduce Audio
  Noise, Extract Audio / Extract Audio from Video), and tool search shows
  categories.
- Multi-file results have Save all on the desktop, and archive extraction
  keeps subfolders on disk and in the server's `artifacts.zip`.
- Settings that rarely change the output explain when they matter; a lone
  `fps_from` or `fps_to` in Shift Subtitles is invalid input; behaviour that
  changed silently (format-changing compress, subtitle file over `stream`)
  now warns.
- TSV and NDJSON results save as `.tsv` / `.ndjson`, audio bit depth is read
  from the output, color names use CIELAB distance, and default subtitle
  names no longer repeat the language code.
- Live system dashboards stop animating between polls (much lower CPU on
  WebKitGTK), run one poll at a time, and Pause stops polling.
- Option buttons wrap instead of being clipped, format dropdowns support
  type-ahead, and the ICC drop zone ignores clicks that started elsewhere.
- Text fields no longer truncate silently at their length limit; the field
  shows the error instead.
- Watermark Video clamps the margin so the watermark stays on the frame.
- TIFF, TGA, QOI and PPM outputs preview in the GUI, ASS and QOI get proper
  MIME types, and the audio preview explains files it can't play.
- QR Code Generator and Styled QR Code check the content against the chosen
  error correction level's capacity before Run.
- Extract Frames in scene mode reports "no frames matched" for JPEG/WebP
  instead of an FFmpeg encoder error.
- Text to Speech splits long lines before Piper, so max-length text no longer
  crashes it.
- Compare Text rounds similarity to three decimals and labels change counts
  with their unit (lines, tokens or characters).
- Video to GIF accepts 2 colours, the field's minimum, instead of failing in
  FFmpeg's palette generator.

## [0.1.0-alpha.1] - 2026-11-02

The first public alpha. Full notes: [docs/releases/v0.1.0-alpha.1.md](docs/releases/v0.1.0-alpha.1.md).

### Added

- 249 tools in 12 categories: images, video, audio, speech, PDF and documents,
  files, text, developer, data, network, design and system.
- One engine behind five ways in: the desktop app, a self-hosted web service,
  the `dogubako` CLI, an HTTP API with a generated OpenAPI document, and an MCP
  server for AI agents (stdio and HTTP).
- Desktop app for macOS on Apple silicon (macOS 15+), built with Tauri 2.
- App-managed engines on macOS: FFmpeg, qpdf, Poppler, ExifTool and 7-Zip ship
  inside the app; ImageMagick, Tesseract, Ghostscript, Pandoc, whisper.cpp and
  Real-ESRGAN download into the app's own folder on first use, at pinned,
  checksum-verified versions.
- Homelab Docker image with every engine installed from a pinned Debian 13
  snapshot.
- Web UI redesign ("Paper with frosted panels"): a home bench for recent files,
  a drop screen that suggests the likeliest tools, ⌘K search, light and dark
  themes, and phone layouts.
- Plain-words mode (opt-in, off by default): describe what you want in the
  search box and a model you choose (OpenAI, Anthropic, OpenRouter, Ollama,
  LM Studio or any compatible endpoint) runs or opens the right tools. Steps
  that use the network, write to folders or change files ask first.
- Self-hosting: accounts, per-agent scoped tokens, audit log, SSRF-guarded
  network tools, optional bubblewrap sandboxing, Tailscale and systemd examples.
- Documentation site (docs.dogubako.app), website (dogubako.app) and an alpha
  trailer.
- `THIRD_PARTY_NOTICES.md`, generated by `packaging/release/notices.py`.

[Unreleased]: https://github.com/Mischa-dev/Dogubako/compare/v0.1.0-alpha.3...HEAD
[0.1.0-alpha.3]: https://github.com/Mischa-dev/Dogubako/releases/tag/v0.1.0-alpha.3
[0.1.0-alpha.2]: https://github.com/Mischa-dev/Dogubako/compare/v0.1.0-alpha.1...v0.1.0-alpha.2
[0.1.0-alpha.1]: https://github.com/Mischa-dev/Dogubako/releases/tag/v0.1.0-alpha.1
