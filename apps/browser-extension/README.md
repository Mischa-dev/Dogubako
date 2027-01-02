# Dogubako browser extension

Right-click an image, a PDF link, any linked file or selected text on a web page and open it in Dogubako. The whole browser edition (`web/`, the same build as demo.dogubako.app) ships inside the extension, so every tool runs on the computer, works offline, and nothing is uploaded.

Status: first working version (alpha). Not submitted to any store.

## What it adds

| Where you right-click | Menu |
| --- | --- |
| An image | **Dogubako ›** Open in Dogubako…, Convert to PNG / JPEG / WebP, Compress, Remove metadata, Copy text from image (OCR) |
| A link to a PDF | **Dogubako ›** Open PDF in Dogubako…, Compress PDF, Turn PDF pages into images |
| Any link | Open linked file in Dogubako… |
| Selected text | Open selected text in Dogubako… (arrives as `selection.txt`) |
| The toolbar button | Opens Dogubako in a tab |

An action with a tool opens that tool with the file and settings filled in; press **Run**. "Open…" shows the usual *What do you want to do?* screen. A second action goes to the Dogubako tab that is already open, so files collect in one place (the **Files** page).

## Load it (no store needed)

Build first (see below), or download the `dogubako-extension` artifact from a CI run and unzip the package you need.

**Chrome, Edge, Brave, Arc**

1. Open `chrome://extensions` (Edge: `edge://extensions`).
2. Turn on **Developer mode**.
3. Click **Load unpacked** and pick `build/browser-extension/chrome` (or the unzipped `dogubako-extension-chrome-*.zip`).
4. Pin the Dogubako icon if you like, then right-click any image.

**Firefox 140 or newer**

1. Open `about:debugging#/runtime/this-firefox`.
2. Click **Load Temporary Add-on…** and pick `build/browser-extension/firefox/manifest.json` (or the `dogubako-extension-firefox-*.zip`).
3. Temporary add-ons are removed when Firefox quits. A permanent install needs a signed package from addons.mozilla.org.

## Permissions and privacy

- `contextMenus`: the right-click entries.
- `activeTab`: after a right-click, read a file from the page's own site.
- Optional host access, asked for one site at a time: a file on another site (an image CDN) needs permission to read from that site. The browser asks the first time; say no and Dogubako explains how to save and drop the file instead.

The extension reads the file from the site it is already on, then hands it to its own page through IndexedDB. Its page allows connections only to itself (the same Content-Security-Policy as the hosted edition), so no tool can contact a server. `blob:` images that exist only inside a page can't be read; Dogubako says so.

## Build

```sh
npm run build:browser --prefix web      # the browser edition, see docs/BROWSER.md
node apps/browser-extension/build.mjs   # -> build/browser-extension/{chrome,firefox} and ZIPs
```

`--app <dir>` wraps another build of the browser edition, such as an unzipped `dogubako-browser` CI artifact. The packages are about 140 MB unpacked and 50 MB zipped, mostly the engines (FFmpeg, ImageMagick, Tesseract, Pandoc, the Rust tools).

## Test

```sh
node apps/browser-extension/test/e2e.mjs build/browser-extension/chrome [--shots dir]
```

The test loads the unpacked extension in Chromium, serves a page with an image, a PDF and a WAV, and runs the same code a menu click runs (automation can't open the browser's own context menu). It checks the tool pre-selection, a real conversion, tab reuse, selected text, the OCR, PDF and FFmpeg engines, the message for a file it may not read, and that the page makes no outside requests. Firefox is checked with `npx web-ext lint --source-dir build/browser-extension/firefox` (0 errors; the remaining warnings are `innerHTML` inside bundled libraries).

## Files

- `manifest.json`: shared Manifest V3; `build.mjs` adds the Chrome service worker or the Firefox background script and Gecko settings.
- `src/background.js`: menus, reading the clicked file, finding or opening the Dogubako tab.
- `web/src/lib/extension.ts`: the app side; takes the handoff and opens the tool or the drop screen. It does nothing outside the extension.

## Before a store release

- Store listings, screenshots and a privacy statement (Chrome Web Store, Edge Add-ons, addons.mozilla.org). AMO reviews the bundled source; document the build.
- No video or site downloading in store builds (business plan rule); the browser edition has none.
- The toolbar opens the site's front page inside the extension; an extension-specific start screen (recent files, pinned tools) would suit it better.
- Drag a file onto the toolbar icon is not possible in Manifest V3; a side panel (Chrome) or sidebar (Firefox) would allow it.
