# Building

## Prerequisites

* Rust ≥ 1.95 (`rustup`), a C compiler (some crates build bundled C: SQLite, libwebp, WebRTC VAD)
* Node.js ≥ 20 and npm (web UI)
* Desktop only: Tauri 2 system dependencies —
  Linux: `libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev`;
  macOS: Xcode command-line tools; Windows: WebView2 (preinstalled on Windows 11) + MSVC build tools.

## Web UI

```sh
cd web
npm ci
npm run dev        # http://localhost:5173, proxies /api and /mcp to 127.0.0.1:8420
npm test           # vitest
npm run build      # → web/dist (embedded into the server binary)
```

## CLI + server

```sh
cargo build --release -p dogubako-cli        # target/release/dogubako
./target/release/dogubako server start       # http://127.0.0.1:8420
```

The server embeds `web/dist` at compile time in release builds (debug builds
read it from disk), so build the web UI first. Without it the server still
works and serves a short notice at `/`.

Feature flags trim the tool catalog for smaller binaries:

```sh
cargo build --release -p dogubako-cli --no-default-features --features dogubako-tools/text,dogubako-tools/image,dogubako-server/all-tools
```

## Desktop app (Tauri 2)

```sh
cargo install tauri-cli --version '^2'
cd apps/desktop/src-tauri
cargo tauri dev        # runs Vite dev server + app
cargo tauri build      # .dmg/.app, .msi/.exe, .deb/.rpm/.AppImage
```

The desktop crate is a separate Cargo workspace so that building the server
never requires GTK/WebKit.

A plain build uses whatever engines are installed on the machine. To ship the
pinned engines inside the macOS app (and let it download the on-demand ones),
assemble them first and add `--config tauri.engines.conf.json`; see
[ENGINES.md](ENGINES.md#building-the-engines).

## Tests

```sh
cargo test --workspace                       # ~210 Rust tests; tests needing missing programs skip
cargo clippy --workspace --all-targets -- -D warnings
cd web && npm test
```

Integration tests use FFmpeg, ImageMagick, ExifTool, qpdf, Poppler,
Ghostscript, Tesseract and 7-Zip when installed (CI installs them on Linux).
Optional: `DOGUBAKO_TEST_MODELS=<dir>` with model files enables model-based tests.

To check video output through the CLI, use Python 3, FFmpeg 6 or later with
libx264 and libwebp, and ffprobe. These checks generate small local clips and
compare decoded colors, frame times, duration, orientation and warnings.

```sh
cargo build --locked -p dogubako-cli --no-default-features --features dogubako-tools/media
DOGUBAKO_BIN=target/debug/dogubako python3 crates/tools-media/tests/video_cli.py -v
```

To use the same inputs in the browser, generate them in a new folder with
`python3 crates/tools-media/tests/video_cli.py --fixtures /tmp/video-fixtures`.
For example, use Video Preview Clip on `halves.mp4` with two 2-second segments.
The output should play red for two seconds, then blue for two seconds,
with one transition. For Video Thumbnail, try `ending.mp4` in time mode.
99% is blue at 9.900 seconds and 100% is green at 9.967 seconds.

## Docker

```sh
docker build -t dogubako .
docker build --build-arg WITH_WHISPER=1 -t dogubako:whisper .
```
