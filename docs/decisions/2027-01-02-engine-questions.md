# Four engine questions

Decided by Mischa on 2 January 2027. These close the four open questions in
the plan to replace Dogubako's external engines with its own code
([plan](https://claude.ai/artifact/5ok4Gd5z6PvD2fcRAVqrSL), "Open
questions"). Tool ids and parameters stay the same unless a row below says
otherwise.

| # | Question | Decision |
|---|---|---|
| 1 | iPhone photos (HEIC) | Read HEIC with the operating system's own reader where there is one, skip it elsewhere, and never write HEIC. |
| 2 | AI tools | One shared model runner (ONNX Runtime) for every AI tool. |
| 3 | Server version | FFmpeg stays in the homelab / Docker image. |
| 4 | PostScript | Keep PostScript and EPS as an optional download (Ghostscript) instead of dropping them. |

## 1. HEIC: read with the system's reader, never write

HEIC photos are HEVC (H.265) images. HEVC is covered by patent pools; the
decoders that ship with macOS, iOS and Safari are already licensed. Shipping
our own HEVC decoder or encoder would put that licensing on Dogubako.

What Dogubako does today (checked on `main` at 359588f):

| Where | Reads HEIC | Writes HEIC |
|---|---|---|
| macOS app | Through the ImageMagick download (libheif + libde265 inside the pack) | Yes: `image.convert` and `image.resize` offer **HEIC** as an output format when ImageMagick is installed (the pack also carries x265) |
| Linux app, CLI, server | Through a system ImageMagick built with libheif | Same, when the system ImageMagick can write HEIC |
| Docker image | Debian's ImageMagick (libheif) | Same |
| Browser edition | Yes, in every browser, through the bundled ImageMagick WASM module, which includes libheif and libde265 | No (the option is shown as unavailable) |

What changes:

* **Writing HEIC goes away.** The HEIC output option leaves `image.convert`
  and `image.resize`. A saved pipeline or script that asks for
  `format=heic` gets a clear error that names JPEG, AVIF or WebP instead.
  This takes away something people can do today on desktop and server.
* **macOS reads HEIC with the system's reader** (`sips`, Image I/O) before
  anything else, so HEIC photos open without the ImageMagick download.
* **Linux, the CLI and servers** keep reading HEIC through an ImageMagick the
  person installed on their system. That is their system's reader; Dogubako
  does not ship it.
* **The browser edition** should read HEIC only where the browser itself can
  (Safari today). Today it decodes HEIC in every browser through the
  ImageMagick WASM module, which carries an HEVC decoder. Removing that
  needs a WASM build of ImageMagick without libheif, or the planned
  replacement of ImageMagick in the browser. Until then it stays as it is,
  and HEIC keeps working in Chrome and Firefox. When it goes, people on
  Chrome and Firefox lose HEIC input in the browser edition.
* **The managed ImageMagick pack** should drop libheif, libde265 and x265
  once macOS reads HEIC with `sips`. This is a packaging change
  (`packaging/engines/engines.toml`) that needs the engine source check
  green first.

HEVC *video* (the `libx265` encoder in FFmpeg) is not part of this decision.

## 2. One shared model runner

Every AI tool (background removal, upscaling, text to speech, speech to
text, OCR outside the Mac) moves onto one model runner built on ONNX
Runtime, linked into Dogubako through the `ort` crate, with Core ML on the
Mac. The browser edition uses ONNX Runtime Web, so the same model files run
in both. Models keep coming from **Settings → Models**, verified by SHA-256.

Order: background removal first (rembg's models are already ONNX and already
downloadable in Settings → Models, so the Python rembg install goes away),
then Real-ESRGAN, Piper voices, OCR and speech. Each tool keeps its old
engine as a fallback for one release, like the PDF work.

Status: the runner is `crates/infer`, and `image.remove_background` runs on
it (masks match rembg's within 0.1/255 on average). ONNX Runtime's prebuilt
library needs glibc 2.32 and GCC 13's libstdc++ on Linux, so the builds for
older distros leave the runner out and keep rembg. Loading ONNX Runtime as
an on-demand download instead of linking it would remove that exception.

## 3. FFmpeg stays on servers

Linux servers have no VideoToolbox and no WebCodecs, so FFmpeg remains the
codec backend in the homelab image. The desktop app and the browser move to
the own media pipeline (phase 3 of the plan); the Docker image keeps FFmpeg
baked in at a pinned version. Nothing changes for server users.

## 4. PostScript stays, as an optional download

Ghostscript stays available as an on-demand download in the macOS app (it
already is one) and in the Docker image. Today it is used only by the lossy
presets and grayscale option of `pdf.compress`; no tool reads `.ps` or `.eps`
files yet. When our own compressor replaces Ghostscript for `pdf.compress`,
Ghostscript's remaining job is PostScript and EPS input, offered only when
the download is installed. Nobody loses a feature.
