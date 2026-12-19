//! The images embedded in a PDF, found by interpreting each page with hayro
//! (so inline images, form XObjects, patterns and annotations count, like
//! Poppler's `pdfimages`).
//!
//! JPEG and JPEG 2000 streams are written as they are stored; everything
//! else is decoded (any filter, any colour space) and written as PNG, with
//! its soft mask as alpha. A JPEG's soft mask is written next to it as a
//! grayscale PNG, as `pdfimages -all` does.

use dogubako_core::prelude::*;
use hayro::hayro_interpret::font::GlyphRun;
use hayro::hayro_interpret::hayro_syntax::object::{Array, Name, Stream};
use hayro::hayro_interpret::hayro_syntax::{Filter, Pdf};
use hayro::hayro_interpret::kurbo::{BezPath, Rect};
use hayro::hayro_interpret::{
    interpret_page, BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageData,
    ImageDrawProps, InterpreterCache, InterpreterSettings, SoftMask, TransformExt,
};
use image::ImageEncoder;

/// One image as `pdfimages -list` describes it, with its file.
pub struct Extracted {
    pub page: u32,
    pub num: u32,
    /// image, stencil or smask
    pub kind: &'static str,
    pub width: u32,
    pub height: u32,
    pub color: String,
    /// image, jpeg, jpx, jbig2 or ccitt
    pub encoding: &'static str,
    pub interpolate: bool,
    /// Stored stream size in bytes.
    pub stored: usize,
    pub extension: &'static str,
    pub bytes: Vec<u8>,
}

/// Every image drawn on pages `first..=last` (1-based), in drawing order.
/// `keep` sees each image's size before it is decoded; `false` skips it.
pub fn extract(
    pdf: &Pdf,
    first: u32,
    last: u32,
    mut keep: impl FnMut(u32, u32) -> bool,
    mut each: impl FnMut(Extracted) -> ToolResult<()>,
    cancelled: &dyn Fn() -> ToolResult<()>,
) -> ToolResult<()> {
    let cache = InterpreterCache::new();
    let mut num = 0u32;
    for (i, page) in pdf.pages().iter().enumerate() {
        let n = i as u32 + 1;
        if n < first || n > last {
            continue;
        }
        cancelled()?;
        let mut device = Collector {
            page: n,
            num: &mut num,
            keep: &mut keep,
            out: vec![],
            error: None,
        };
        let (w, h) = page.render_dimensions();
        let mut ctx = Context::new(
            page.initial_transform(true).to_kurbo(),
            Rect::new(0.0, 0.0, w as f64, h as f64),
            &cache,
            page.xref(),
            InterpreterSettings::default(),
        );
        interpret_page(page, &mut ctx, &mut device);
        if let Some(e) = device.error {
            return Err(e);
        }
        for e in device.out {
            each(e)?;
        }
    }
    Ok(())
}

struct Collector<'k, K: FnMut(u32, u32) -> bool> {
    page: u32,
    num: &'k mut u32,
    keep: &'k mut K,
    out: Vec<Extracted>,
    error: Option<ToolError>,
}

impl<K: FnMut(u32, u32) -> bool> Collector<'_, K> {
    fn push(&mut self, mut e: Extracted) {
        e.page = self.page;
        e.num = *self.num;
        *self.num += 1;
        self.out.push(e);
    }
}

fn png_gray(data: &[u8], w: u32, h: u32) -> ToolResult<Vec<u8>> {
    let mut out = vec![];
    image::codecs::png::PngEncoder::new_with_quality(
        &mut out,
        image::codecs::png::CompressionType::Default,
        image::codecs::png::FilterType::Adaptive,
    )
    .write_image(data, w, h, image::ExtendedColorType::L8)
    .map_err(|e| ToolError::failed(format!("writing PNG: {e}")))?;
    Ok(out)
}

fn png_image(img: &ImageData, alpha: Option<&[u8]>) -> ToolResult<Vec<u8>> {
    let (w, h) = (img.width(), img.height());
    let alpha = alpha.filter(|a| a.len() == (w * h) as usize && a.iter().any(|&v| v != 255));
    let (buf, kind): (Vec<u8>, _) = match (img, alpha) {
        (ImageData::Rgb(d), None) => (d.data.clone(), image::ExtendedColorType::Rgb8),
        (ImageData::Luma(d), None) => (d.data.clone(), image::ExtendedColorType::L8),
        (ImageData::Rgb(d), Some(a)) => (
            d.data
                .as_chunks::<3>()
                .0
                .iter()
                .zip(a)
                .flat_map(|(c, &a)| [c[0], c[1], c[2], a])
                .collect(),
            image::ExtendedColorType::Rgba8,
        ),
        (ImageData::Luma(d), Some(a)) => (
            d.data.iter().zip(a).flat_map(|(&l, &a)| [l, a]).collect(),
            image::ExtendedColorType::La8,
        ),
    };
    let mut out = vec![];
    image::codecs::png::PngEncoder::new_with_quality(
        &mut out,
        image::codecs::png::CompressionType::Default,
        image::codecs::png::FilterType::Adaptive,
    )
    .write_image(&buf, w, h, kind)
    .map_err(|e| ToolError::failed(format!("writing PNG: {e}")))?;
    Ok(out)
}

/// pdfimages' short colour-space names.
fn color_name(stream: &Stream<'_>) -> String {
    let dict = stream.dict();
    let name_of = |n: &[u8]| -> &'static str {
        match n {
            b"DeviceGray" | b"G" | b"CalGray" => "gray",
            b"DeviceRGB" | b"RGB" | b"CalRGB" => "rgb",
            b"DeviceCMYK" | b"CMYK" => "cmyk",
            b"ICCBased" => "icc",
            b"Indexed" | b"I" => "index",
            b"Separation" => "sep",
            b"DeviceN" => "devn",
            b"Lab" => "lab",
            b"Pattern" => "pattern",
            _ => "-",
        }
    };
    if let Some(n) = dict
        .get::<Name<'_>>(b"ColorSpace")
        .or_else(|| dict.get::<Name<'_>>(b"CS"))
    {
        return name_of(&n).into();
    }
    if let Some(a) = dict
        .get::<Array<'_>>(b"ColorSpace")
        .or_else(|| dict.get::<Array<'_>>(b"CS"))
    {
        if let Some(n) = a.iter::<Name<'_>>().next() {
            return name_of(&n).into();
        }
    }
    if matches!(stream.filters().last(), Some(Filter::JpxDecode)) {
        return "-".into();
    }
    "-".into()
}

fn encoding_of(stream: &Stream<'_>) -> &'static str {
    match stream.filters().last() {
        Some(Filter::DctDecode) => "jpeg",
        Some(Filter::JpxDecode) => "jpx",
        Some(Filter::Jbig2Decode) => "jbig2",
        Some(Filter::CcittFaxDecode) => "ccitt",
        _ => "image",
    }
}

fn interpolates(stream: &Stream<'_>) -> bool {
    let d = stream.dict();
    d.get::<bool>(b"Interpolate")
        .or_else(|| d.get::<bool>(b"I"))
        .unwrap_or(false)
}

impl<'a, K: FnMut(u32, u32) -> bool> Device<'a> for Collector<'_, K> {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_glyph_run(&mut self, _: &GlyphRun<'_, 'a>, _: DrawProps<'a>, _: &DrawMode) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}

    fn draw_image(&mut self, image: Image<'a, '_>, _: ImageDrawProps<'a>) {
        if self.error.is_some() {
            return;
        }
        let (w, h) = (image.width(), image.height());
        if !(self.keep)(w, h) {
            return;
        }
        match image {
            Image::Stencil(s) => {
                let stream = s.stream();
                let mut bytes = None;
                s.with_stencil(
                    |luma, _| bytes = Some(png_gray(&luma.data, luma.width, luma.height)),
                    None,
                );
                match bytes {
                    Some(Ok(bytes)) => {
                        let e = Extracted {
                            page: 0,
                            num: 0,
                            kind: "stencil",
                            width: w,
                            height: h,
                            color: "-".into(),
                            encoding: encoding_of(stream),
                            interpolate: interpolates(stream),
                            stored: stream.raw_data().len(),
                            extension: "png",
                            bytes,
                        };
                        self.push(e);
                    }
                    Some(Err(e)) => self.error = Some(e),
                    None => {}
                }
            }
            Image::Raster(r) => {
                let stream = r.stream().clone();
                let encoding = encoding_of(&stream);
                let only = stream.filters().len() == 1;
                let has_mask = {
                    let d = stream.dict();
                    d.contains_key(b"SMask") || d.contains_key(b"Mask")
                };
                let base = |kind, color: String, encoding, extension, bytes| Extracted {
                    page: 0,
                    num: 0,
                    kind,
                    width: w,
                    height: h,
                    color,
                    encoding,
                    interpolate: interpolates(&stream),
                    stored: stream.raw_data().len(),
                    extension,
                    bytes,
                };
                if only && matches!(encoding, "jpeg" | "jpx") {
                    let ext = if encoding == "jpeg" { "jpg" } else { "jp2" };
                    let e = base(
                        "image",
                        color_name(&stream),
                        encoding,
                        ext,
                        stream.raw_data().into_owned(),
                    );
                    self.push(e);
                    if has_mask {
                        let mut mask = None;
                        r.with_rgba(
                            |img, alpha| {
                                if let Some(a) = alpha {
                                    mask = Some(
                                        png_gray(&a.data, a.width, a.height)
                                            .map(|b| (b, a.width, a.height)),
                                    );
                                }
                                let _ = img;
                            },
                            None,
                        );
                        match mask {
                            Some(Ok((bytes, mw, mh))) => {
                                let mut e = base("smask", "gray".into(), "image", "png", bytes);
                                (e.width, e.height) = (mw, mh);
                                self.push(e);
                            }
                            Some(Err(e)) => self.error = Some(e),
                            None => {}
                        }
                    }
                    return;
                }
                let mut png = None;
                r.with_rgba(
                    |img, alpha| {
                        png = Some(png_image(&img, alpha.as_ref().map(|a| a.data.as_slice())))
                    },
                    None,
                );
                match png {
                    Some(Ok(bytes)) => {
                        let e = base("image", color_name(&stream), encoding, "png", bytes);
                        self.push(e);
                    }
                    Some(Err(e)) => self.error = Some(e),
                    None => {}
                }
            }
        }
    }
}

/// pdfimages' size column: `812B`, `12.3K`, `1.20M`.
pub fn short_size(n: usize) -> String {
    let n = n as f64;
    if n < 1024.0 {
        format!("{n}B")
    } else if n < 1024.0 * 1024.0 {
        format!("{:.1}K", n / 1024.0)
    } else {
        format!("{:.2}M", n / 1024.0 / 1024.0)
    }
}
