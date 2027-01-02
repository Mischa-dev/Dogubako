# Standalone browser edition

With individual files or pasted input, the browser edition can run 193 of the built-in tools. Browsers with a read-only directory picker can run eight more, for 201 of the 225 built-ins. Files, history and outputs belong to the current tab. Use **Save** or **Download all (.zip)** before reloading. The **Files** page lets you reuse an output as the input to another tool and remove files to free space.

The browser edition opens on the tools, inside a small site: documentation, MCP setup, pricing, downloads, About and account pages live in `web/src/site/` and appear only in this edition. Desktop and server builds leave them out. The documentation pages there are a copy: after editing `site/src/content/docs`, run `python3 scripts/gen-docs.py` from `web/` (it needs `pip install markdown`).

## Browser extension

The same build also ships as a Chrome, Edge and Firefox extension with right-click actions for images, PDF links, linked files and selected text. See `apps/browser-extension/README.md`.

## Open a build

1. Download **dogubako-browser** from the artifacts on a successful GitHub Actions CI run. Extract the ZIP.
2. Publish the extracted contents to a static HTTPS host, or serve the directory on your own machine.

   ```sh
   python3 -m http.server 8080 --bind 127.0.0.1 --directory /path/to/extracted-folder
   ```

3. Open `http://localhost:8080/` for a local build. A static host only serves application files. Processing runs in a dedicated Web Worker and never needs a Dogubako API, account or token. ES modules and workers require HTTP or HTTPS.
4. For disconnected use, open **Settings → General → Offline access → Save offline copy** while connected. The app shows the actual download size and checks the files before activating the copy. Return to the same address after the download finishes. The offline copy stores app files and engines. Your documents and output history stay in the tab. After an update, new tabs use the new edition. Open tabs keep their original tools and files until you close or reload them. Dogubako reclaims old engines on subsequent app activity once those tabs are gone.

Use HTTPS or localhost for secure-context browser APIs.

### Privacy guarantee and hosting headers

The page carries a Content Security Policy that allows connections only to its own origin, `blob:` and `data:`. Neither the app nor a document shown in a preview can contact another server. Workers do not inherit a page's `<meta>` policy, so the build also writes `_headers`, which Cloudflare Pages and Netlify apply to every file. On other hosts, send the `Content-Security-Policy` header from that file for all paths. Static hosts limit the size of a file (Cloudflare Pages allows 25 MiB), so the build splits larger engines into numbered parts, which the app reassembles. CI fails if any file is over that limit. The public demo at https://demo.dogubako.app/ is this build on Cloudflare Pages' free plan. `scripts/smoke-browser.mjs` serves these headers and fails on any policy violation.

The edition includes a web app manifest, so browsers can install it as an app. An installed app saves its own offline copy. The bundle works under a subdirectory. The ordinary Dogubako server and desktop builds keep their existing startup paths. On a static distribution deliberately served alongside a Dogubako API, `?mode=server` opts into that server's login, uploads and processing.

## Coverage

| Category | Browser tools | Native catalog |
| --- | ---: | ---: |
| Image | 28 | 30 |
| Video | 26 | 27 |
| Audio | 21 | 21 |
| Speech and subtitles | 5 | 10 |
| PDF and documents | 25 | 27 |
| Files and folders | 13, plus 8 with the directory picker | 23 |
| Text | 27 | 27 |
| Developer | 34 | 34 |
| Data | 12 | 12 |
| Network and web | 8 | 18 |
| Design | 9 | 9 |
| System | 0 | 12 |

The catalog includes only registered handlers and adjusts options for bundled engines. The bundled FFmpeg (@ffmpeg/core 0.12) crashes in its VP9 encoder, so WebM output uses VP8 and the VP9 options are unavailable. Its MJPEG encoder is run with the standard Huffman tables, because the default optimal tables corrupt that build's heap. English OCR works on images and scanned PDFs. Media tools use software encoders. PDF compression supports lossless repacking. The network category includes local URL, IP, subnet, certificate and key inspection. Host diagnostics, live network lookups, destructive filesystem operations, several model-dependent tools and LibreOffice conversions require an installed edition.

Speech-to-text is not in the browser yet. A December 2026 test compiled the pinned whisper.cpp (v1.7.6) for `wasm32-wasip1` with SIMD and wasm exceptions, and ran it single-threaded under the same WASI shim in Chromium. The 11-second JFK sample took 9 seconds with `ggml-tiny.en-q5_1` (31 MB) and 19 seconds with `ggml-base.en-q5_1` (57 MB), using greedy decoding. That is about four times slower than native code on one thread, and beam search (the native default) took three times as long. The text matched the native output, but segment timestamps did not. Every segment ended at 30 seconds, so subtitles would be wrong until that is fixed. Shipping it also needs quantized models served from the site's own origin, because the policy above blocks Hugging Face, and Cloudflare Pages caps files at 25 MiB.

The file picker warns as soon as the selected files exceed the per-run limit. Leaving or reloading the page asks for confirmation while a run is in progress or an output has not been downloaded. Runs accept up to 128 MiB of input and the tab keeps up to 512 MiB of selected files and output blobs. Rust image decoding is limited to 32 megapixels. Archive extraction and directory snapshots are limited to 4,096 entries and 128 MiB. Browser memory and codec limits can further reduce the largest workable input. Some files that a desktop engine accepts will exceed those limits on a phone.

Every standalone build compares the compiled Rust tools’ complete specifications with `site/public/tools.json`. A change to a parameter default, enum choice or output contract fails the build even when the tool ID stays the same. Refresh the native snapshot with `npm run gen:tools` in `site/` using an up-to-date native CLI. The check covers only the Rust tools linked into the browser engine. Browser-specific defaults and unavailable formats are applied afterward by the tool’s `refine` function, where the browser engine’s limitation can be explained and tested.

## Build from source

Use Node.js 24, npm, Bash, Rust 1.95 or newer, and a WASI C toolchain for the native codecs. From the repository root on Linux or macOS:

```sh
rustup target add wasm32-wasip1
npm ci --prefix web
export WASI_SDK_PATH="$(bash web/scripts/install-wasi-sdk.sh "$PWD/build/wasi-sdk")"
npm run build:browser --prefix web
python3 -m http.server 8080 --bind 127.0.0.1 --directory web/dist-browser
```

The installer downloads the pinned SDK and verifies its SHA-256. For subsequent builds set `WASI_SDK_PATH` to the existing installation. Cargo uses the workspace lockfile. The build stages the generated Rust module, reads the linked registry and writes a static application to `web/dist-browser/`. `npm run dev:browser --prefix web` starts the browser edition under Vite. The offline download is available in production builds.

## Verify the built edition

From `web/` after building:

```sh
npm test -- --maxWorkers=2
npx playwright-core install chromium
node scripts/smoke-browser.mjs
```

The smoke test mounts the built app beneath a URL prefix on a GET-only static host. It checks a text transformation, a QR code ZIP download, reusing the PNG in the QR reader, a Pandoc conversion and clearing history on reload. Chromium also scans a real directory and checks the downloaded CSV manifest. Any API or external request fails the test. The WASM fixtures exercise the compiled engines, including file contents and round trips. Engine source references, third-party notices and licenses ship alongside the distribution in `licenses/`.
